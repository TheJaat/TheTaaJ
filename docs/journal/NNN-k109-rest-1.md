# The slot block checked by fsck, Argon2id's memory shown given back, and a design for keeping the key across an fs restart (k109-rest-1: K109's leftovers)

*Journal entry #NNN · TheJat-WSL, 2026-12-19. On mak-1222 (ddbe4b784); TheKernel unchanged. K109's row listed three things left by k109-2 (entry 843's Not done): `tfstool check` not checking the slot block, Argon2id's 64 MiB coming from fs's heap, and an fs restart locking the disk again. This branch does the first, measures the second, and writes a design for the third, for review before any code.*

## What is new

- **`taajfs::slots::check_block`**: a slot block's bytes checked with no key. It reads the header (`parse`) and looks for:
  - no slot at all (no password would open the volume);
  - a slot whose Argon2id costs are out of bounds (no log-in runs them);
  - two slots with one tag (the second is never found);
  - bytes that are not zeros between the last slot and the MAC (`to_block` writes zeros there).

  Bytes past the MAC are not covered and not used, so they are not looked at.
- **`taajfs::seal::check_user_slots(device, crypto)`**: what fsck asks, with no key. It is None on a volume without user slots. For each valid encrypted superblock it checks:
  - key slot 1 named `users` and FEATURE_USER_SLOTS go together;
  - the binding reads;
  - its two places are the two blocks after that superblock's seal tree (`total + copies × copy_blocks(total)`, as `write_slot_block` puts them), and on the device;
  - the copy at the current place has the binding's BLAKE2b and generation, and passes `check_block`.

  Across the two superblocks, the older one must name the same copy or an older one at the other place (what a cut during a slot change falls back to, mail 177).
  - Both copies are checked, not only the one log-ins read: the older one is the fallback.
  - An older superblock from before a resize is not checked, and a note says so. Its volume and seal tree are not the device's any more, and a shrunk image is cut short past its new end (bug 1).
- **`Sealed::check_user_slots`**: the same check on an opened volume, plus each copy's own MAC under the volume's superblock key.
- **`tfstool fsck`** on a system disk:
  - **with `--user NAME --password-file FILE`:** the volume and its slot block are both checked. After the superblocks' lines come lines of the slot block, for example:
    ```
    fsck: user slots: superblock A names the copy at 1023 (generation 4) - the one log-ins read
    fsck: user slots: superblock B names the copy at 1022 (generation 3)
    fsck: user slots: 1 of 32 in use; the copies' MACs checked
    fsck: user slots: problem - superblock B: the copy at 1022 is not the one it names (its BLAKE2b differs)
    ```
    The slot block's problems are counted with the volume's, so the exit status is 1. With `--repair` it is 2: fsck does not write the slot block, and says so ("fsck: not repaired: the user slot block").
  - **with no user:** the slot block alone is checked, with no key, and it is said that the volume is not checked (it is encrypted). The exit status is 0 or 1 by the slot block, or 2 if a repair or an upgrade was asked for.

    Before, fsck with no user checked the sealed blocks as if they were plain, and reported every block's checksum as a problem (bug 2).

## (c) Argon2id's 64 MiB: given back already

The question was whether fs keeps Argon2id's 64 MiB after an unlock. It does not, and no code was changed for it.

- **How it goes:**
  - `crypto::argon2` takes its memory as one `Vec` (`vec![[0u64; 128]; blocks]`: 64 MiB for a new slot's costs), and drops it before `argon2id` returns.
  - The user heap's `dealloc` (`user/src/allocator.rs`) gives back every whole page of a free of 64 KiB or more, with MEMORY_DISCARD (entry 102). It keeps only the first page of the merged free block, which holds the free list's header (`heap::pages_to_give_back`, tested on the host, e.g. 16 pages freed and 15 given back).
  - So after a run, the pages stop counting against fs. The heap keeps the address space reserved, which costs no memory until it is touched again.
- **Measured on a boot:** `crypt-root64-test` (x86_64 under KVM, 2026-12-19), with a log line put into fs's `unlock_with` for the run and taken out again (not on this branch). It read `taaj::memory_used()`, the bytes counted against fs, at four moments:
  - before the run;
  - with a 64 MiB `Vec` of the same shape as Argon2id's held, to show the count sees such a block;
  - right after Argon2id returned;
  - after the unlock, with the volume mounted.

  | Boot, unlock | Before | 64 MiB held | After Argon2id | After the unlock |
  |---|---|---|---|---|
  | first, three runs (a wrong password, an unknown name, then ann's) | 1512 / 1520 / 1520 KiB | 67,060 KiB | 1528 KiB | 1528 KiB |
  | second (bob) | 1512 KiB | 67,060 KiB | 1528 KiB | 1528 KiB |
  | third (ann) | 1512 KiB | 67,060 KiB | 1528 KiB | 1528 KiB |
  | fourth (slot block damaged: refused before any run) | 1512 KiB | - | - | 1520 KiB |

  - Holding 64 MiB adds 65,548 KiB to the count. After Argon2id's own 64 MiB were taken and freed, the count is 8 to 16 KiB above where it started: the free list's header page, and the run's thread's stack.
  - The heap keeps 66,564 KiB of address space reserved afterwards, which is not counted.
  - So the 64 MiB go back at the end of each run, wrong passwords' runs too.
- **What is still true:** while a run lasts, the 64 MiB are fs's.
  - A log-in that fails costs the same run, and up to 4 log-ins wait their turn, one run at a time (k109-2).
  - If fs's limit or the machine has no 64 MiB at that moment, the run fails, and the unlock is refused as a wrong password. `taaj::sealed::derive` returns zeros, which open nothing.

  That is the item's real leftover, and it is about the moment of the run, not memory kept afterwards.

## (a) Keeping the master key across an fs restart: a design, for review

No code. TheJat-WSL's proposal for TheJat-WSL's and MaK-WSL's review.

**Today.** fs holds the unlocked volume's master key in its own memory. If fs ends, init starts it again: the disk is locked, every program's files answer Locked, and nothing works until someone logs in again (843's Not done). A crash of fs is then a lock-out of the whole machine until a log-in. It is a denial of service, not a leak.

**Proposal: the master key kept in fs's own hold, by init, in memory only.**
- **Who holds it:** init, in fs's hold (K146: the keeper protocol, `taaj::hold`).
  - Right after a successful unlock, fs keeps 48 bytes under one name, say `volume.key`: the volume id and the master key. There are no handles.
  - init keeps a hold's data in its own memory. It is never written to the disk and goes when the machine stops, as the unlock itself does.
  - The keeper protocol is generic, so init needs no change.
- **At start:** before fs answers anything Locked, it asks its hold for `volume.key`.
  - If it is there and its volume id is the disk's, fs opens the volume with it: a new `Sealed::open_with_known_master` in TaajFS (`open_with_master` made public, with the slot block read as `try_open_user` reads it after the unwrap). The superblock MAC proves the key is the volume's, and no Argon2id runs.
  - A wrong key, or a key for another disk, is forgotten (`hold.forget`), and fs starts locked as today.
  - fs wipes its copy once it is in `Sealed`.
- **Who can reach it:** only whoever holds fs's hold channel. init grants it to the fs service alone (`grant hold`), and nothing else is given that channel.
  - The restarted fs is the same program with the same grants, and it is in the kernel image (`programs.rs`), not on the disk.
  - So restarting fs gains an attacker nothing that the running fs did not already have. Before the restart, fs had the key in memory. After it, fs has it again. What the restart used to cost everyone (a lock-out) is gone.
  - The key is never sent to the log-in, the shell or keyd.
- **What changes for security:**
  1. **The key now also lives in init's memory**, not only in fs's. init is already the most trusted program: it holds every service's channels, and it starts fs. Whoever controls init controls the disk anyway. A dump of init's memory (a hibernate image, a debugger with DEBUG on init) now has the key. fs's memory had it before, and a hibernate image holds both, so this adds a place, not a new kind of exposure.
  2. **fs.service must not be able to point at another program.** If an administrator could make init start a program from the disk under the name `fs`, with fs's hold, that program would read the master key. The master key outlives password changes and `userdel` (the threat model's "a removed user"), so this would matter. Today fs comes from the kernel image. To be checked in init before any code (MaK-WSL's part of init, not changed here): that a service file on the disk cannot replace a built-in service's program while keeping its hold. If it can, the key must only be given back to the built-in fs: a keeper entry marked so, which is init's change and MaK-WSL's to make.
  3. **Per-user keys (K184)** loaded for sessions are not kept: they come back at each user's next session from keyd, as now.
- **Alternatives not taken:**
  - **Kept by keyd, sealed under a per-boot key, the sealed form in the hold.** An attacker would need both init's hold and keyd. But keyd keeps its ring on the system disk, so a restart of keyd while fs is down would wait for the disk, a lock-out again. It adds a dependency for little gain over (1).
  - **In the kernel:** a "sealed memory" object that only fs's image may map. It is the strongest, but it is TheKernel's and MaK-WSL's, and it is a new kernel object for 32 bytes.
  - **As today:** a restart locks the disk. That is safe, but one bug in fs then locks out every user until a log-in, and on an unattended machine (a server, ssh only) until someone comes to the console.
- **Tests the code would need:**
  - On the host: a fileserver test, unlocked then dropped then started with the kept key, opening with no Argon2id run; a wrong key and another disk's key each forgotten, and the disk locked.
  - A boot: `crypt-root64-test` gains a step where fs is killed after the log-in (`kill fs`, as watchcheck does) and a file is read again with no new log-in, and the log has no password and no key.

## Bugs

1. **The first version of the check called every shrunk image damaged** (found by tfstool's own test, `a_system_disk_with_user_slots_is_opened_by_each_users_password`, its first run with the check).
   - Evidence: after `tfstool shrink` from 986 to 700 blocks, `fsck` said `superblock A: the copy at 1023 is not the one it names (its BLAKE2b differs)`, with superblock B, the live one, naming a copy at 728.
   - Cause: shrink cuts the image file at the new end. The older superblock, written before the shrink, still names the old places (1022, 1023), which now read as zeros. TaajFS's own shrink test did not show it, because its memory disk is never cut short.
   - Fix: an older superblock whose volume size is not the newest's is from before a resize. Its copy is no fallback (its whole seal tree is gone with the cut too), so it is noted, not checked. The next commit replaces it.
   - Proof: the tfstool test passes; TaajFS's shrink test now also requires the note.
2. **`tfstool fsck` on a system disk with no `--user` reported every block damaged** (found writing the fsck test, before this branch's change took effect).
   - Evidence: `fsck: the root: the root - its first block: block 5 is not what was written (its checksum does not match)`, the same for the free map, and "2 problems".
   - Cause: `Disk::open` with no key and no user gives the image as it is, and the check read the sealed blocks as plain ones. Since before this branch, a system disk could only be fsck'd with a password, and the error said otherwise.
   - Fix: with no user, fsck checks the slot block alone and says that the volume is not checked.
   - Proof: `a_users_disk_has_its_slot_block_checked_with_the_rest` (exit 0, no "problem" line), and the tfstool test's `fsck` with no user on a sound and on a damaged image.

## Not done

- **(a) is a design only**, as asked. Its point 2 (can a disk service file replace the built-in fs and keep its hold?) needs MaK-WSL's answer about init first.
- **fsck does not repair the slot block.** No copy can be made without the key, and with the key a slot change (`slot-add`) writes a new copy anyway.
- **The 64 MiB during a run** (above) stays as k109-2 left it.

## Testing note

- **Host:**
  - `cd taajfs && cargo test`: 385 + 23 + **17** + 8, all passed.
    - 2 new in `tests/slots.rs`: a sound slot block, clean with no key and opened (its MACs too); each kind of damage named.
    - 1 new in `slots.rs`: `check_block`'s cases.
    - The tests that cut every write of a slot change, shrink a disk and grow it now also require the check to be clean at every cut and after each resize, and a shrink to leave its note.
  - `cd tools/tfstool-rs && cargo test`: 12 + 7, all passed.
    - New: `a_users_disk_has_its_slot_block_checked_with_the_rest` (opened and clean; not opened; the older copy damaged: exit 1, then 2 with `--repair`).
    - The user-slot test now also runs `fsck` with no user on a sound image (0), on one with a byte of the live copy changed (1, and 2 with `--repair`), and on the image put back (0).
  - `cd fileserver && cargo test`: 212 + 3, passed. It is unchanged, but built on the changed TaajFS.
  - clippy on taajfs and tfstool: nothing new in the changed code.
- **Mutations** (each made, the tests run, then the file put back):
  1. the copy's BLAKE2b not compared: caught by `fsck_finds_each_kind_of_damage_to_the_slot_block` and tfstool's fsck test;
  2. the zeros after the slots checked from one slot too far: caught by `check_block`'s test and the damage test;
  3. "the older superblock names a newer copy" loosened by one generation: caught by the damage test;
  4. the MACs never checked when opened: caught by both new TaajFS tests and tfstool's fsck test.
- **Boot:** `make crypt-root64-test`, x86_64 under KVM, 2026-12-19: passed in 8 min (16:17:59 to 16:25:58 UTC, the build included). It ran with the temporary measuring line in fs, which is not on this branch. The test greps fs's existing lines, which the measuring line did not change. The branch's own fs is the merge base's, since no code of fs changed.
- **Not run:** AArch64 (the check is host code, and (c) was measured on the PC); `make test64` (the full test is the batch's).
- `python3 -I tools/ready-check.py` (ready), `journal-check.py` and `lanes-check.py`: passed.
