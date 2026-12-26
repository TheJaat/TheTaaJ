# taajfs-fallback-1: a mount, and fsck, take the older superblock slot when the newer one's root or free map does not read - said loudly, never silently

*Journal entry · TheJat-WSL, 2026-12-26. On stack-night-1 (caa700246). TheKernel unchanged. The TaajFS case `lies` found (K214, big-usb-fault-1, seed 60), for J115's crash safety.*

## Step 0: what was there

- **The item.** No row of its own: it is the gap big-usb-fault-1's journal (K214, "What TaajFS does on the next mount") left for "the J115 mount-fallback lane". J115's row (docs/items/era-14.md) is the small-files work. Its crash rules came with j115-3 (version 22: a commit's record, `check::record_holds`, `check::live_slot`).
- **Branches.** No branch has it: `git branch -r` shows nothing for fallback or a mount's slot (`aa64-stack-slot-1` and `dump-slot-1` are other things). big-usb-fault-1 is not pushed: it is a local branch (worktree TheTaaJ-hib, d3ca94b47), read from there. Its tools (tools/wcache.py, tools/faults.py's `lies`) are what this lane's test needs; they are not merged into this branch (a scratch branch merges them for the run).
- **Journals read.** 190 (fsbench: blocks and flushes a change; nothing on slots). 382 (soak-1: a power cut as QEMU killed, `cache=unsafe`; "a disk whose write cache loses writes is not modelled" - what K214's wcache now models). big-usb-fault-1's entry, the seed-60 evidence below.
- **The code.** `check::live_slot` (the newer slot unless its record does not hold), `Volume::open` (takes `live_slot`'s pick), `Volume::mount` (the map on the disk, or a walk of the tree that makes it again), `check::check` (fsck: the same `live_slot`, and a `fallback` for repair only when the live tree's root does not read), `commit_unforgetting` (the record lists `self.written`; more than `RECORD_MAX` blocks give an empty record and a flush first).

## Why

K214's lying disk cache (`lies`) acks FLUSHes early and loses the writes at the cut. At seed 60, run 0, the disk after the cut had:

- slot A, generation 443, valid, its record holding - so `live_slot` took it;
- its root's first block (7185) and its free map's index (7188) not what was written (checksums);
- slot B, generation 442, valid. With A zeroed, B mounts: 15 directories, 402 files, one damaged data block (6785, file fa96).

fs refused the whole volume ("volume is damaged: block 7185 ..."), packages and swapd failed with it, and no shell came up. The older slot was nearly whole and was never tried.

How slot A's record could hold with its root lost: a record lists what the commit wrote only if that fits in one block (`RECORD_MAX`); a bigger commit writes an empty record, which holds, and flushes before its superblock. A lying cache acks that flush and loses the tree. An empty record cannot tell. (Or, as the K214 entry guessed, the blocks were written before the commit's record began. Either way the record holds and the root does not read: the fix below does not depend on which.)

## Design (written before the code)

### What a mount needs of a slot (the "essentials")

1. **A valid superblock** (its own checksum) - as before.
2. **Its commit's record holds** (version 22) - as before, `live_slot`: a newer slot whose record does not hold is passed over.
3. **Its root's first block** reads and matches the superblock's `root_check` (version 8; on a volume with copies, J116, its copy will do). A mount whose map reads never read the root before; now it does, one block.
4. **Its free map** reads whole (index, groups, chunks, each with its check) - **or**, if it does not, the walk that makes it again from the tree reads every metadata block it needs (the mount did that walk already: `rebuild_free_map`). A newer slot whose map is damaged but whose tree is whole is not passed over: its tree is newer and whole, and the map is made again from it, as before.

That is everything `Volume::mount` reads before it answers, except the quotas' file. That one is not essential: if it does not read, the quotas are counted again from the tree, so it never decides alone.

### What a mount does

- Takes `live_slot`'s pick and tries 3 and 4 on it.
- If they fail with a checksum error or `Corrupt` (a block outside the volume, a loop, a map that does not hold together), and the other slot is valid, tries the other slot the same way. If that one mounts, it is the volume's. `Volume::fallen_back()` says, in words, which slot and generation were taken, which were not, and why (the block and its check).
- If both fail: the first slot's error, as before. A clean refusal, no write.
- **Not on a device error** (an I/O error, a disk gone): that says nothing about what was written, and the next commit after a fallback writes over the newer slot. A disk unplugged for a moment must not roll a volume back. Not on `Locked` either.
- fs says it on its console line whenever a fallback happened, in capitals, whatever its quiet setting.

### What fsck does

- `check::slots` (and so `check::check` and `tfstool dump`) uses the same rule through `check::mount_needs`: the live slot is the one a mount would take.
- `Report::fallen_back` says why. tfstool's fsck prints the passed-over slot with that reason, not the record's.
- fsck writes nothing. `--repair` (asked for) works on the slot taken, and its commit goes over the other, as every commit does.

The two rules are written twice (the volume's steps, and `mount_needs` over a borrowed device). The host tests check that they agree in every case they build: the slot fsck says is live is the one the mount took.

### Writes after a fallback, and the newer slot's evidence

- **The mount writes nothing.** fs's first change commits as always: to the slot that is not the mounted one, which is the abandoned newer slot. So the first commit after a fallback writes over the bad superblock.
- This is how commits work: the only other slot holds the one tree that reads. Writing over it instead would lose everything. A read-only mount until someone looks would keep the evidence, but the system would not come up (fs refusing writes is what kept the shell away at seed 60). The choice: the evidence is the log line, at the mount, before any write - the slot, its generation, the block that does not read and why. `tfstool fsck` on the image says the same without writing. The abandoned tree itself cannot be read (its root or map is gone), so nothing more of it is lost.
- **Blocks the newer commit used.** The older slot's free map marks only the older tree's blocks. Blocks only the newer commit used are free in it, and the session after the fallback may give them out. That is safe: nothing the mounted tree reaches points to them, and the newer commit is abandoned. Until the next commit lands, the newer superblock still points at them. A cut in that window: the next mount finds the newer slot's root and map still failing their checks (written over with other bytes, they still do not match: CRC32, one chance in 2^32 a block) and falls back again; the older slot's blocks are marked used in its map, so nothing of it was given out.
- **The older tree is not promised whole.** Once the newer commit "landed", the blocks it freed (the older tree's alone) could be given out to the changes after it. Under a lying cache that commit did not land, and the older tree may have lost blocks to those changes: seed 60's slot B has one damaged data block. Every block is read through its check (version 8), so such damage is an error on that file, never wrong bytes. fsck reports it and `--repair` removes the file.
- **The generation.** The next commit writes generation (mounted + 1), which is the abandoned slot's number again. Nothing depends on a generation being new: the record carries the generation of the commit that wrote it, but a superblock points at its own record. Left as it is.

### Not on bad data blocks

A mount does not fall back for a newer slot whose metadata reads but some file's data does not:
- the newer tree is the newest whole namespace, with every change acked since the older one; one damaged file is that file's error (EIO), and fsck finds it;
- the older tree is likely worse, not better: its own blocks were the ones free for reuse after the newer commit;
- finding out would mean reading every data block at each mount: minutes on a big disk.

The same holds for a damaged directory deep in a newer tree whose map reads: the mount never reads it, and fsck reports it.

## What was built

- **`check::mount_needs(device, sb)`** (taajfs/src/check.rs): what a mount needs of a slot beyond its superblock and record.
  - Its root's first block, read through `Walker::read_meta`: the superblock's check, or the block's copy on a volume with copies.
  - Its free map through `read_map`. If the map does not read, a walk of the tree with data not read (`verify_data = false`): no `Root`, `Directory` or `Damaged` problem, which is the walk a mount does to make the map again.
  - Err: what does not read, in words.
- **`check::slots_why`**: `live_slot`'s pick, unless `mount_needs` fails on it and holds on the other valid slot. Then the other slot, with `fallback_words`: the slot taken and its generation, the slot passed over and its generation, why, and (if the passed-over one is newer) that its commit's changes are lost and the next commit writes over it. `check::slots` is now `slots_why` without the words, so `check::check` and `tfstool dump` agree with a mount.
- **`Report::fallen_back`**: the words, with `passed_over` set to the slot not taken. `check::repair` with a fallback commits the slot taken first (`open_for_repair` and `finish_repair`, as the old `Kind::Root` fallback did), so mounts stop falling back.
- **`Volume::mount`** (taajfs/src/volume.rs) is now `mount_slot` on `open`'s pick, then, on an error that is damage (`damage()`: a checksum, `Corrupt`, `Magic`), `mount_slot` on the other slot.
  - `mount_slot` / `mount_map` do the old steps (the map, or the walk that makes it again) after one new read: the root's first block through its check.
  - A device error, or `Locked`, is returned as before, with no fallback.
  - If the other slot does not mount either (or is not valid), the first slot's error is returned: what callers saw before.
  - The quotas are loaded after the slot is chosen. They are not essential (an unreadable quotas file is counted again).
  - `Volume::fallen_back()` gives the words.
- **The test build's walk at mount** (`check_against_walk`) no longer refuses a tree that is damaged under a map that reads. A mount never walks it, so in tests it would have caused a fallback that production never makes (found by the deeper-damage test, under Bugs).
- **fs** (user/src/bin/fs.rs, `ready`): `[fs] TAAJFS FELL BACK TO THE OLDER SUPERBLOCK SLOT: <words>`, printed whatever `say` is set to, before anything is written. **fileserver**: `DiskStore::fallen_back`.
- **tfstool** fsck prints `- passed over: a mount cannot read it (below)` and `fsck: fell back: <words>`. Its exit status stays 0 for a fallback whose tree is whole: the slot taken is whole, as with a record passed over. `--repair` acts on a fallback even when the check is otherwise clean. dump prints `fell back: <words>` in place of the record line.

## Bugs

- **The seed-60 gap itself** (K214's evidence, above): a newer slot whose record holds but whose root and free map do not read was taken, and fs refused the whole volume.
  - Cause: `live_slot` asks only whether the record holds. An empty record (a commit of more than `RECORD_MAX` = 510 blocks) holds whatever else did not land.
  - Fix: the essentials rule above.
  - Proof: the host test `a_big_commit_whose_tree_a_lying_cache_lost_falls_back_and_the_next_commit_is_safe` builds that state exactly (an empty record, every other block the commit wrote back as it was) and mounts the older slot. faults64 at seed 60 recovers (Tests).
- **Found while testing, in the test build only:** `Volume::mount`'s test-only walk (`check_against_walk`, which compares the map read with the tree) failed the mount on any damaged block in the tree, even under a map that reads.
  - With the fallback, that made test builds fall back where production would not: the first version of `a_newer_slot_whose_map_reads_is_kept_for_damage_deeper_in` showed fsck and the mount naming different slots.
  - Fix: at mount, that walk passes over damage and puts the map back as it was read.
  - `wrong_bytes_from_the_disk_are_an_error_never_data` had asserted the old test-only refusal ("the walk of the test build reads every directory and inode"). It now asserts what production does: the newer tree is mounted, and the damaged directory is that directory's error.
- **Tests that asserted a refusal now see a fallback:**
  - `a_damaged_tree_is_refused_at_mount` (a directory looping back to the root, two names for one directory) and `a_damaged_big_inode_is_refused_at_mount` damage only the newest commit, so the older slot now mounts. `refused_at_mount` checks both: with the newest slot alone the mount is still refused (`Corrupt`, no endless walk); with both slots, the older one is taken and the reason given.
  - check.rs's `a_live_root_that_cannot_be_read_falls_back_to_the_other_slot` now finds the older slot live with no problem. Its repair commits that tree, and the next mount does not fall back.
  - tfstool's `dump_refuses_to_go_round_a_loop` now sees the dump fall back too. The looping slot alone is still caught.
  - tests/sealed.rs's flipped-bit test lets a block in use read without an error only when the mount fell back. The bytes it reads must still be the expected ones.

### Found by the independent review (second commit)

- **(High) fsck fell back on a device error or `Locked`, and `--repair` made it permanent.**
  - Cause: `check::mount_needs` reads through the walker and `read_map`, which turn every device error into words, and `slots_why` fell back on any Err. A device error on the newer root made fsck pick the older slot, and `tfstool fsck --repair` (which always repairs when `fallen_back` is set) committed it: the newer generation lost for good, where the mount (`damage()`) would have refused and kept it.
  - Fix: `mount_needs` reads through a watching device (`Watched`) that notes any read error other than `seal::SEAL_FAILED` (a seal that does not hold is damage, as a checksum is; `KEY_ABSENT` is `Locked`, not damage). Its Err is now `Need::Damaged(words)` or `Need::Unread(words)`, and `slots_why` falls back on `Damaged` alone - as `Volume::mount` does. `check::check`'s older `Kind::Root` fallback (which `repair` also acts on) is skipped likewise for a root the device did not give.
  - Test: `a_device_error_or_a_locked_block_does_not_fall_back` (was `a_device_error_does_not_fall_back`): for an I/O error and for `KEY_ABSENT` on the newer root, the mount refuses (`Device` / `Locked`), `slots_why` keeps the newer slot with no words, `mount_needs` says `Unread`, `check` reports no fallback, and `repair` leaves the newer superblock live - its file reads once the device answers. A `SEAL_FAILED` there falls back in both.
- **(Medium, security) a kept key could mount an older state.** `Sealed::try_open_user_with_key` promises no older state than the newest; with the fallback, one flipped ciphertext byte in the newest root (`SEAL_FAILED`, so `Checksum`, so damage) made fs's restart (k109key-1) mount the older generation with no password.
  - Fix: `Volume::mount_newest` (and `DiskStore::mount_newest`): `mount_slot` on `open`'s pick only, and refused also when the other slot's superblock is newer than the pick (a record that does not hold - the older state `live_slot` alone would give). The device is handed back, nothing written. fs mounts with it after `reopen_kept`; refused, it says so, forgets the kept key, and goes to the locked loop, where a log-in's password open (`DiskStore::mount`, which may fall back) decides.
  - Tests: fileserver `a_kept_key_never_mounts_an_older_state_and_a_password_may` (the root's ciphertext flipped: the kept key's mount refuses with every block unchanged; the password open takes the older slot and says so; a whole disk still mounts with the kept key). taajfs `mount_newest_takes_the_newest_or_nothing` (a bad root: `Checksum`, nothing written, where `mount` falls back; a record that does not hold: refused; whole: taken).
- **Reviewer's notes, both paths into a permanent fallback:**
  - `Volume::read_checked_into`: a block with the wrong checksum is read again from the medium; when that re-read failed with a device error, it reported `Checksum`. Now the device's error (`sealed_error`). Test: `a_reread_the_device_refuses_is_its_error_not_a_checksum`.
  - `seal.rs read_piece`: one copy of a seal-tree piece unreadable and the other not opening gave "not opened" (damage). Now the disk's error: the unread copy may be whole. Test: an added case in tests/sealed.rs's `a_seal_tree_piece_unreadable_in_one_copy_...` (the mount refuses with the disk's error, or mounts without falling back and the read is the disk's error).
- **Found by the re-review (third commit): the scrub stopped at a seal-tree piece unread in one copy.** The `read_piece` change above returned the disk's error for the scrub too (`all`), so `scrub_seals` stopped where it used to count the piece lost and go on. Fix: the disk's error for a read (mount, file reads); the scrub counts it lost and goes on, unless no copy was read at all (an error, as before). Test: the sealed.rs case scrubs that disk (Ok, `lost >= 1`) and one with every copy unread (Err).
- **Found by the re-review (third commit), there before this branch: a record the device did not give passed the newer slot over.** `check::record_holds` took a read error on the newer slot's record (or a block it lists) for "does not hold", so `live_slot` picked the older slot - for password, kept-key and plain mounts alike - and the next commit made it permanent, silently.
  - Fix: `check::record_read` tells the two apart: Ok(false) for a block that does not hold (a checksum, a mismatch, `SEAL_FAILED`), Err (the block and the device's error) for one not read (an I/O error, `KEY_ABSENT`). `live_slot` returns that Err; `Volume::open` then refuses with the device's error (`sealed_error`: `Device` or `Locked`), writing nothing, and `slots_why` (so fsck, dump, repair) refuses with words. `record_holds` stays as the bool, a read error counted as not holding, for the tests that use it.
  - Test: `a_record_the_device_does_not_give_is_refused_not_passed_over`: for the newest record and for a block it lists, each with an I/O error and with `KEY_ABSENT`: the mount refuses (`Device` / `Locked`), so does `mount_newest`, `slots_why` and `check` refuse, `repair` refuses with not one block written. A `SEAL_FAILED` there passes the newer slot over as a bad record always did, fsck agreeing; the device answering, the newest slot.
- **Found by the last review (fourth commit): the refusal above made a medium error permanent.** A block a commit record lists (up to 510, data included) that never reads again refused a plain volume at every boot - the system's own disk would not boot - and fsck, dump and repair dead-ended with it, where the same sector giving wrong bytes took the older slot. Fix: `record_read` reads a block the device does not give `check::RECORD_TRIES` (4) times (TaajFS has no clock: the driver's own retries and timeouts are the pause); still not given, it counts as not holding - the slot before, one commit at most, as for wrong bytes - and `live_slot` returns the block and the error in words, which `Volume::open` sets as `fallen_back` (fs prints its `TAAJFS FELL BACK` line) and `slots_why` returns, so fsck says the same and its repair commits the slot taken. The kept key's `mount_newest` still refuses any pick older than the other superblock. The `KEY_ABSENT` and `SEAL_FAILED` arms stay, with a comment: an encrypted volume writes no record today. Test: `a_record_the_device_does_not_give_is_tried_again_then_passed_over_and_said` (replacing the refusal test): an error that clears within the tries takes the newest slot, nothing said; one that stays (an I/O error, `KEY_ABSENT`) takes the slot before with words naming the block, the error and the tries, nothing written, fsck agreeing word for word, `mount_newest` refusing, the repair committing it and the next mount saying nothing; `SEAL_FAILED` passed over at once with no words. Mutants H1-H8 (no tries again - it lived until the test failed three reads, not `RECORD_TRIES - 1`, a read error refusing, a read error holding, the mount or fsck saying nothing, a seal failure tried again and said, `mount_newest` taking the older pick, a listed block not tried again): all caught. faults64 `lies` at seed 60 rerun on 25ea551b0 (scratch branch 467341b10 with big-usb-fault-1 ec5b4ae26): 1 of 1 recovered, slot B generation 454's root block 7262 bad, slot A generation 453 taken, shell in 9.8 s.
- **Found by the final review (fifth commit): a bad record block could be used again.** After a fallback for a record block that never reads, the commit over the abandoned slot could allocate that block again - for its record or a block it lists - and on a disk that does not remap the sector, every mount would then pass the newest commit over. Fix: the block is kept out of use (`Volume::kept_out`): the mount marks it used after the map is read or made (`keep_out`), and every map a commit writes marks it, walked or not, so it stays used on the disk from then on. A map made again from the tree in a later session (a failed held change; mount with a map that does not read has nothing to go on) reads the blocks the old map had used that nothing reaches and keeps those that do not read (not after a commit whose changes could not be compared - the snapshots changed - where every block the old tree alone reached would be read: a bad sector freed there is found again by the next fallback, one commit lost). fsck reads the leaked blocks too: those that do not read are not reported as lost but as `N blocks marked used that nothing reaches, kept out of use because they would not read (bad sectors): ...` (`Report::kept_out`, tfstool prints it), the check stays clean, and they count as reached so a repair - the fallback's own commit, or one with other problems - keeps them marked. The fallback words end `; it is kept out of use`. Test: `a_record_block_that_never_reads_is_kept_out_of_use_and_never_falls_back_again` (a disk that never remaps, for the record and for a block it lists: fallback, then six commit-mount rounds each taking the newest slot with the bad block in no record and still used; a rebuild keeps it; fsck clean saying it is kept out; a repair with a damaged inode to remove keeps it), and `a_record_the_device_does_not_give_is_tried_again_then_passed_over_and_said` now without remapping (the fallback's repair keeps it out; the next mount says nothing). Mutants K1-K10 (the mount keeping nothing out, `mount_map` not marking it, the commit's map leaving it free, a rebuild freeing it, a rebuild reading no lost block, fsck calling it lost, either repair keeping nothing out, fsck's pick keeping nothing out, the words not said): all caught (K4 and K7 lived until the test rebuilt the map and repaired with a problem to fix; the first found the later-session gap the sweep closes).
- **Found by the kept-out round's review (sixth commit): the sweep could read every block a session wrote, and some rebuilds still freed a kept-out block.** The fifth commit's sweep read the blocks used before a rebuild that it no longer reached: after a failed commit (`commit_held`, `change` after a later failure, the copies rollbacks) that is every block the session wrote - with the disk gone, a read timeout each, seconds to minutes, and then all of them kept out as "bad sectors". And the rebuilds it skipped (a commit whose map is walked; a mount whose map does not read) could free a kept-out block after a remount. Fix:
  - The volume keeps the bits of the map on the disk (`on_disk`: read at mount, or written by the last commit). A sweep (`sweep_bad`) reads only blocks that map marks used and that nothing reaches now - what the map kept out and its own leaks, a few - never a block written since (fresh, a held tree's): those are not in it.
  - Every rebuild sweeps so. A commit whose map is walked carries them too: the old tree is walked as well and its blocks left out of the sweep (it frees them).
  - `SWEEP_ERRORS` (3) device errors in a row end the sweep unless the live superblock still reads from the medium (bad sectors side by side); if it does not, the disk is gone, and the sweep keeps nothing new.
  - `kept_out` is a `BTreeSet`.
  - A mount whose map does not read has no bits to keep: a kept-out block is free again there, found again by the next fallback if a record lists it (one commit).
  - The test build's walk at every commit and mount (`check_against_walk`) puts `kept_out` back after its own rebuild, so it hides nothing.
  - Tests: `a_failed_commit_on_a_disk_going_keeps_nothing_out` (held changes of 60 blocks, their commit refused, those blocks then not read: none read, nothing kept out, under 100 reads in all though the mount's map had a 300-block file since removed, the volume going on); `a_sweep_stops_on_a_disk_gone_and_keeps_bad_sectors_side_by_side` (gone: 3 reads and the superblock's, nothing kept; ten bad sectors side by side on a disk that answers: all kept); `a_snapshot_deleted_reads_none_of_the_blocks_it_frees` (400 blocks freed, under 200 reads); the never-falls-back test now takes and deletes a snapshot across remounts and the bad block stays used.
  - Mutants S1-S9 (the rebuild sweeping what was used before it, no stop on errors in a row, a stop keeping what it found, no superblock probe, the walked commit carrying nothing or sweeping the old tree too, `on_disk` not set at a commit or at mount, the rebuild sweeping nothing): all caught (S1, S5, S6 and S7 lived until the tests above were made to reach `commit_held`'s rollback, the test build stopped hiding the walked commit's loss, and the read counts were asserted).
- `check::repair`'s comment said "nothing committed then" for an Err; with mends, rounds and a fallback's commit before a later failure, that was not true. It now says what stays done.

## Tests

### Host (taajfs/src/volume.rs, check.rs; tools/tfstool-rs)

Each test checks that fsck (`check::slots_why`) and the mount name the same slot, and that both fell back or neither did (`fsck_and_mount`). Each newer commit in them is a big one (`third()`: `RECORD_MAX + 40` blocks), so its record is empty and holds. A commit whose record lists its root and map is already passed over by `live_slot` when they do not land: that was the first try's lesson.

- `a_newer_slot_whose_root_does_not_read_falls_back_to_the_older`: the root's first block. The older slot is taken, the words name the slot, generation and block, the older tree is read as it was (the newer file NotFound, never other bytes), fsck is clean and says passed over.
- `a_newer_slot_whose_map_and_tree_do_not_read_falls_back`, on a volume big enough for a map chunk after its index: each map block. Alone, there is no fallback (the newer tree is whole and its map is made again; the newer file reads). With the newer file's inode also damaged, the older slot is taken and the words say the map and tree.
- `a_newer_slot_whose_map_reads_is_kept_for_damage_deeper_in`: an inode, an index block and a data block of the newer file. No fallback; the file reads as an error and the rest of the tree reads.
- `both_slots_unreadable_is_a_clean_refusal`: both roots. `Checksum(newer root)` as before, fsck reports with no fallback, and nothing is written (`writes_left = 0`).
- `a_whole_newer_slot_is_taken_with_no_fallback`: no fallback, and the mount writes not one byte.
- `a_device_error_or_a_locked_block_does_not_fall_back` (renamed and widened by the review fixes, under Bugs): an I/O error on the newer root. `Error::Device`, no fallback.
- `a_newer_root_with_a_good_copy_does_not_fall_back` (J116 copies): read from its copy, no fallback.
- `an_older_slot_that_does_not_read_falls_forward_to_the_newer`: the newer slot passed over for its record and the older one's root bad. The newer is taken, said so (with no "is lost": nothing newer was passed over), and its one bad block is that file's checksum error. fsck says the older slot was passed over.
- `a_big_commit_whose_tree_a_lying_cache_lost_falls_back_and_the_next_commit_is_safe`: seed 60 as it happened, then the next commit cut at every write. Each cut: the volume mounts, the older tree reads as it was, the new file is there or NotFound. When it finishes, there is no fallback, the commit went over the abandoned slot, and fsck is clean.
- tfstool: `a_newer_root_that_does_not_read_is_passed_over_and_said` (fsck's lines, exit 0, `--repair` commits the slot taken, and the next mount does not fall back). `dump_refuses_to_go_round_a_loop` as changed (Bugs).
- Whole suites: `cargo test` in taajfs (487 + 24 + 26 + 12 + 1), tools/tfstool-rs (4 + 20 + 13), fileserver (261 + 7 + 3 + 6): all pass. `cargo clippy --tests` in taajfs: nothing on the changed lines.

### Mutants

14 hand mutants, each applied alone with the tests run, then restored (a script, not committed). 13 were caught from the start or after one test was added:
1. no fallback;
2. a fallback on device errors too;
3. the mount not reading the root;
4. fsck not reading the root;
5. fsck stopping at a map that does not read;
6. fsck not counting a damaged file as damage;
7. fsck falling back to a slot that does not read either;
8. a refusal giving the second error;
9. the slot letters swapped;
10. repair not committing a fallback;
11. the test build's walk refusing damage at mount again;
12. `passed_over` not set for a fallback (it lived, then `an_older_slot_that_does_not_read_falls_forward_to_the_newer` was added and caught it);
13. fsck `--repair` passing over a fallback.

The 14th (the other slot's superblock checked before trying it) lived because the check was redundant: `open` finds no superblock there and the first error is returned. The check was taken out.

### Review fixes: mutants

9 more hand mutants (the same script way), each alone:
- F1 the watch never noting an unread block; F2 `slots_why` falling back on `Unread`; F3 `check`'s root fallback on an unread root; F4 a seal failure counted as unread: caught by `a_device_error_or_a_locked_block_does_not_fall_back`.
- F5 the re-read's device error said `Checksum`: caught by `a_reread_the_device_refuses_is_its_error_not_a_checksum`.
- F6 `read_piece` back to "not opened" with a copy unread: caught by the sealed.rs case.
- F7 `mount_newest` calling `mount`: lived against the fileserver test alone (the newer-superblock check refuses the fallen-back pick anyway, a second guard); caught by `mount_newest_takes_the_newest_or_nothing` (the error is then not the root's `Checksum`) when run with it.
- F8 `DiskStore::mount_newest` as `mount`: caught by the fileserver test. F9 the newer-superblock check off: caught by `mount_newest_takes_the_newest_or_nothing`.

Re-review fixes, 8 more (G1-G8), each alone, all caught: the scrub stopping at a piece unread in one copy (G1), going on with no copy read (G2), a read going on with a copy unread (G3) - by the sealed.rs case; a record's read error counted as not holding (G4), a seal failure on a record counted unread (G5), a listed block's read error not counted (G6), `open` picking a slot on a record error (G7), fsck picking one (G8) - by `a_record_the_device_does_not_give_is_refused_not_passed_over`.

Whole suites after the re-review fixes: taajfs (490 + 24 + 26 + 12 + 1), tools/tfstool-rs (4 + 20 + 13), fileserver (262 + 7 + 3 + 6 + 0): all pass.

Whole suites after the first review fixes: taajfs (488 + 24 + 26 + 12 + 1), tools/tfstool-rs (4 + 20 + 13), fileserver (262 + 7 + 3 + 6 + 0): all pass.

### Boots

After the sweep fixes (sixth commit): `make quickboot64-test` (shell in 1.224 s), `fstools64-test` and `power64-test` passed; suites taajfs (494 + 24 + 26 + 12 + 1), tools/tfstool-rs (4 + 20 + 13), fileserver (262 + 7 + 3 + 6 + 0) all pass.

After the final review's fix (bad blocks kept out): `make quickboot64-test` (shell in 1.598 s), `fstools64-test` and `power64-test` passed; suites taajfs (491 + 24 + 26 + 12 + 1), tools/tfstool-rs (4 + 20 + 13), fileserver (262 + 7 + 3 + 6 + 0) all pass.

After the last review's fix: `make quickboot64-test` (shell in 1.260 s), `tfscrypt64-test`, `fstools64-test` and `power64-test` passed; suites taajfs (490 + 24 + 26 + 12 + 1), tools/tfstool-rs (4 + 20 + 13), fileserver (262 + 7 + 3 + 6 + 0) all pass.

After the re-review fixes: `make quickboot64-test` (shell in 1.541 s), `tfscrypt64-test`, `fstools64-test` and `power64-test` passed.

After the review fixes: `make quickboot64-test` (shell in 2.232 s), `tfscrypt64-test`, `fstools64-test`, `power64-test` and `crypt-restart64-test` (the kept key's path in fs) passed.

On a55752da9 (this branch):
- `make quickboot64-test`: passed, the shell in 1.206 s.
- `make power64-test`: passed.
- `make fstools64-test`: passed (quota, fstrim, growfs, fsck clean).
- `make fsbench64-test`: passed on both machines. Blocks read to mount are the same 7 as without the root read (the host count, `fileserver/examples/blocks.rs`, run both ways): the root was read during the mount already.
- `make tfscrypt64-test`: passed (an encrypted volume).

### faults64 with `lies`

On a scratch branch, `taajfs-fallback-scratch` (local, not pushed): this branch with big-usb-fault-1 (ec5b4ae26, its kernel 77e9392c) merged in, for tools/wcache.py, faults.py's `lies` and taajmachine.py.

- **`make faults64 FAULTS_RUNS=1 FAULTS_KINDS=lies SOAK_SEED=60`: 1 of 1 recovered.** The same shape as K214's: slot A, generation 441, its root's first block 7187 not what was written; slot B, generation 440, taken. fsck says `fsck: slot A: valid, generation 441, version 22 - passed over: a mount cannot read it (below)` and `fsck: fell back: slot B (generation 440) taken, not slot A (generation 441): its root's first block: block 7187 is not what was written (its checksum does not match) - what slot A's commit changed is lost, and the next commit writes over slot A`. One data block was damaged (6773, fa94: detected), 1 acked file was lost to the lie, and the reboot reached the shell in 9.6 s. Before, the same seed gave "NOT RECOVERED ... no shell within 180 s".
- **Seeds 60-67** (faults.py run directly with `--runs 8 --seed 60 --kinds lies`, from a copy that keeps every run's logs): 8 of 8 recovered.
  - Seed 60 fell back again, with other numbers: generations 464/463, root block 7295.
  - The reboot's log has `[fs] TAAJFS FELL BACK TO THE OLDER SUPERBLOCK SLOT: slot A (generation 463) taken, not slot B (generation 464): its root's first block: block 7295 ...`, then `[fs] ready: TaajFS on the disk, 9467 of 16384 blocks free ... mounted in 68.122 ms`, and init started every service.
  - `tfstool fsck` on that disk after the reboot: slots at generations 491/492, no fallback (the abandoned slot was written over by the first commits), and one problem, the damaged data block of fa116, lost to the lie and reported.
  - Seeds 64 and 67 passed over a newer slot for its record, as before. Seed 62's lie damaged an inode and a data block of two files under a map that reads: no fallback (by design), reported by fsck. The other four lost 0 to 2 acked files and nothing else.
  - No run read a byte wrong.

## What is next

1. **`lies` into faults64's default kinds.** K214 kept it out because of this gap. With it fixed, 9 of 9 lies runs here recovered. Whether to add it is the faults lane's call: big-usb-fault-1 is not merged yet, and its Makefile help text and `DEFAULT_KINDS` comment name this gap.
2. **mnt** (other disks and sticks) mounts through `DiskStore::mount` too, so it falls back the same way, but it prints nothing about it. A line like fs's, in its four mount paths, is small.
3. **The evidence beyond the log line.** The abandoned slot's superblock is written over by the first commit. If a copy of it were ever wanted, it would go into a file (say `/.taajfs-abandoned`) in that first commit. Not done: the line says everything the superblock says that matters, and the tree under it cannot be read.
4. **Why the record held at seed 60.** `RECORD_MAX` (510 blocks) is the likely answer: a commit that big writes an empty record. A record of two blocks, or a commit split before it outgrows one, would let `live_slot` see the loss itself. That is J115's commit format, not done here.

## The goals

Crash safety first: a disk that lies about its flushes, which TaajFS cannot prevent, now costs the last commit and the blocks the lie took, not the whole volume. Nothing is read wrong, every fallback is said before anything is written, and fsck and the mount agree by test.

## Testing note

    cd taajfs && cargo test fall_back falls_back falls_forward refused_at clean_refusal no_fallback locked_block good_copy lying deeper_in wrong_bytes reread mount_newest unreadable_in_one_copy record_the_device_does_not_give never_falls_back_again keeps_nothing_out sweep_stops snapshot_deleted_reads
    cd tools/tfstool-rs && cargo test a_newer_root_that_does_not_read
    cd fileserver && cargo test kept_key
    make quickboot64-test fsbench64-test fstools64-test power64-test tfscrypt64-test crypt-restart64-test

With big-usb-fault-1 merged (its tools):

    make faults64 FAULTS_RUNS=1 FAULTS_KINDS=lies SOAK_SEED=60

It says `1 of 1 runs recovered`, with fsck's `fell back: slot B (generation N-1) taken, not slot A (generation N): its root's first block: ...` in the verdict. The ack timing varies, so a seed may land differently. `FAULTS_RUNS=8` from seed 60 gave 8 of 8 here.

- Reviewed: the whole diff re-read as a reviewer.
  - Error paths: the device is always handed back on a failed slot (`mount_slot` returns it). The first error is kept for a refusal. Device errors and `Locked` never fall back - in the mount, and (after the review) in fsck and its repair.
  - Writes: the mount writes nothing. A whole-slot test compares every block, and the refusal test runs with `writes_left = 0`. One exception: a volume with copies mends a bad metadata block from its copy as it reads it (j116-mend-1), with the same bytes its pointer says, as before.
  - The test-only walk restores the map state it replaced.
  - Encrypted volumes: a seal that does not hold is a checksum (`sealed_error`), so they fall back the same way. The flipped-bit test in tests/sealed.rs exercises it.
  - No debug output left.
  - Found: the redundant validity check (mutant 14), taken out. The words claimed "what slot X's commit changed is lost" also when the slot passed over is the older one; now said only for a newer one.
- Reviewed (review fixes): the second diff re-read as a reviewer.
  - `Watched` only forwards reads; its writes are refused, but `mount_needs` never writes (the walker and `read_map` only read).
  - The first unread error is kept; a later `SEAL_FAILED` read does not hide it, and a `Damaged` result means no read failed except seals.
  - `mount_newest` hands back the device on every refusal, and loads quotas only after the slot check (no write: `load_quotas` reads).
  - fs: on a refused kept-key mount the region is recovered from the cache (`into_device().into_inner()`), the key forgotten, and the locked loop entered as for a key that does not open.
  - `read_piece`'s `unreadable` counter is gone: any unread copy now gives the disk's error when none opens.
- Reviewed (re-review fixes): the third diff re-read as a reviewer.
  - `record_read` checks the record's checksum, generation and every listed block in the same order as before; only the read error's outcome changed.
  - `live_slot`'s `?` on the older record is reached only when the newer does not hold: a newer record that holds never needs the older one read, as before.
  - `Volume::open` returns the device on the refusal, before any write; `mount_slot` passes no tried slot, so `mount` does not fall back from it.
  - `read_piece`: `unreadable` back, for the scrub's "no copy read at all".
- Reviewed (last review's fix): the fourth diff re-read as a reviewer. `record_read` still reads the record and its blocks in the same order, each read now up to `RECORD_TRIES` times, a seal failure at once; `live_slot` gives words only when the newer was passed over for an unread block and the older holds, so a passing error or a damaged record gives none. `Volume::open` sets them only on its own pick (a wanted slot reads no record). (The test device then stopped failing a block once written, as a disk remapping a sector; a disk that does not remap was the gap the fifth commit closes, and the test no longer remaps.)
- Reviewed (final review's fix): the fifth diff re-read as a reviewer. `kept_out` is set only by `open`'s own pick (a passed-over record block that did not read), by fsck's report (for a repair), and by a sweeping rebuild (blocks the old map had used that nothing reaches and that give a device error - not a seal failure nor a key not loaded); marked used in memory at mount, after every rebuild and in every map written, so it is never handed out. A block read in error once by a sweep stays kept out for that session and in the maps it writes: safe (a leak, said by fsck), never data lost. The test build is told the map marks more than the tree (`lost_blocks`).
- Reviewed (sweep fixes): the sixth diff re-read as a reviewer. A sweep's candidates are `now.freed_since(on_disk)`: bits of the map on the disk only, so a failed commit's blocks (never in it) are never read; the walked commit leaves out the old tree, walked; `on_disk` follows each commit's written map. The error bound is per sweep, with the medium superblock as the probe; on a stop nothing found by that sweep is kept. Blocks a walked commit's sweep keeps stay kept if that commit then fails: real bad sectors, safe. A mount whose map does not read keeps nothing (no bits) - written in Bugs.
