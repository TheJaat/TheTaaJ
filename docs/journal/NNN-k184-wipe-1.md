# K184's last two leftovers: `rm --wipe`, and an existing home sealed with its user's key (k184-wipe-1)

*Journal entry · TheJat-WSL, 2026-12-25. On origin/main (831046758). TheTaaJ: taajfs (volume, format, lib, tests/user_keys.rs, tests/sealed.rs), fileserver (lib, disk, mounts, nodes, tests/user_keys.rs), idl/files.idl (two requests' words, so its generated docs/protocols, header and Rust), user/src (files.rs, session.rs, bin/rm.rs, bin/common/serve.rs, bin/keyring.rs's usage), tools/tfscrypt-test.sh, docs/using-taaj.md, K184's row. TheKernel: kernel64/scripts/user-keys-test.sh, on its branch k184-wipe-1.*

## Step 0: what was left, and where it already was

Nothing may be built twice (the user: "I don't want the rework"), so first what main and every K184 branch hold:

- **K184's row (era-29.md)** left: "that call" (nothing on TheTaaJ called taajfs's `delete_wiped`: "a REMOVE flag, `rm --wipe`, keyring import's file"), and "existing homes are not re-sealed".
- **The branches:** `k184-2`, `k184-3`, `k184-rest-1` to `k184-rest-4` are all merged into main (`git merge-base --is-ancestor`). `tfs-crypt-1` is not, but holds only the design text that tfs-crypt-2 replaced. No other branch (`git branch -r`, every name with k184, wipe, reseal or crypt) has a REMOVE that wipes or a re-seal.
- **The journal:** entry 1134 (k184-rest-4) built `delete_wiped` and the owed wipe at a mount, and said in its Not done: "Nothing calls `delete_wiped` on TheTaaJ yet. The protocol needs a way to ask for it: REMOVE with a flag (as TRIM's `number` = TRIM_ZEROES), a `Store::remove_wiped` [...] and `rm --wipe`". Entry 891 (k184-3) and 1133 (k184-rest-3) give a key to a home only while it is empty (`set_key` refuses NotEmpty), so a home made before the disk had per-user keys, or an administrator's from before k184-rest-3, stays under the disk's key for ever.

So both leftovers were not done anywhere, and this branch does them from main.

## Why

1. **`rm --wipe`.** A key file taken into the key ring (`keyring import seal NAME FILE`) leaves its bytes in the blocks it had. k184-rest-1 gave `fstrim --wipe`, which writes the whole free space over when asked; k184-rest-4 gave a removal and its wipe that are crash-safe together, but nothing asked for it. Between `rm` and `fstrim --wipe` a crash left the bytes where they were, and nothing said so.
2. **Existing homes.** A user's files are sealed with their own key only in a home given that key while empty. On a disk that got per-user keys after its users had homes, or for an administrator made before k184-rest-3, every file stayed readable with the disk's key alone: what K184 is meant to stop.

## What changed

**A wiped removal over the protocol (fileserver, idl).**
- REMOVE with `number` = `REMOVE_WIPED` (1), as TRIM has TRIM_ZEROES. The answer is `WIPED` (u64) then a byte: `WIPE_OWED` (0) the wipe under way, `WIPE_STILL_REACHED` (1) the same but another name of the file or a snapshot still holds its bytes, `WIPE_SEALED` (2) removed only, the disk being encrypted. A service from before this removes the file and answers nothing; the client then says it was removed, not wiped.
- Refused: a directory (IsDirectory), a file someone has open (Busy: its reader keeps its blocks, which the wipe would not reach), and through a user's view (NotPermitted). The wipe writes over the whole disk's free space, as TRIM's does, which only the root channel may ask.
- `Store::remove_wiped` (NotSupported by default); `Mounts` passes it to the base or a stick mounted to be written.
- `DiskStore::remove_wiped`: taajfs's new `Volume::delete_wiped_begin` (the removal and the wipe's record in one commit, as `delete_wiped` does), then the owed wipe begun (`wipe_owed_start`) and stepped between requests exactly as one owed since a crash is (`owed_wipe_step`, k184-rest-4). A crash before it ends leaves it owed to the next mount. One begun while another is under way starts again from the first block (the new removal freed blocks it may have passed). Busy while a TRIM runs.
- `Volume::delete_wiped` now calls `delete_wiped_begin` then `wipe_owed`; its behaviour is unchanged.

**`rm --wipe FILE...` (user).**
- `Files::remove_wiped` and `taaj::files::Wipe` (`Owed`, `StillReached`, `Sealed`, `NotWiped`).
- `rm --wipe`: says `rm: NAME: removed; its bytes are being wiped (the disk's free space written with zeroes)`, or on an encrypted disk `removed; the disk is encrypted, so no wipe is needed`. Exit 1 if a file was removed but not wiped (still reached, or an older file service), as when a removal fails. Not with -r (exit 2).
- keyring's usage text now says `rm --wipe FILE` where it said "rm it, then `fstrim --wipe`".

**An existing home sealed with its user's key (taajfs).**
- `Volume::reseal_begin(home, user)`: needs per-user keys, the live tree, a directory other than the root, a user other than 0, a directory with no other user's key (Exists) and the user's key loaded (Locked). In one commit the home takes the key, so what is made in it from then on is sealed with it at once, and a hidden record in the root (`RESEAL_OWED_FILE`, "\x7freseal-owed": user and path, per home) says the walk is owed. None, and nothing written, if the home has the key and the record does not name it: done before.
- `Volume::reseal_step`: one file or directory a step, depth first. A directory with no key takes it, and its entries are looked at next. A file with no key is written again a 256 KiB chunk at a time, sealed with the user's key (keyed files are never inline, so a small one leaves its inode). Its modified time is kept. One commit per file, apart from anything the caller holds. Another user's file or directory is left as it is and counted. A symbolic link is left: its target is in its inode, under the disk's key as every name is. When nothing is left, the home goes out of the record.
- Crash-safe: a file is sealed with the new key only in the commit that writes it whole; until then it is whole under the old one. The record is in the same commit as the home's key, so a crash at any point leaves it owed, and the next `reseal_begin` (the user's next log-in) walks the home again. Files already done are skipped.
- Locked from a step when the user's key was let go meanwhile; the record keeps it owed.

**The file service and the log-in (fileserver, user).**
- USER_KEY's set (2) on a directory that is not empty begins a re-seal for a user other than 0, and the answer's payload is a byte: 1 if a re-seal was begun or is under way, 0 if not. With user 0 (no key) it is NotEmpty, as before. `Store::user_key_set` returns that bool.
- `DiskStore` keeps the re-seals under way, one per user, and steps them by turns: `Store::reseal_owed` and `reseal_step` (not while changes are refused, as an owed wipe). A user's last session ending drops theirs (the record keeps it).
- serve.rs steps it between requests next to the owed wipe, and its wait gives up at once while one is owed. It logs `user N's home sealed with their own key: F files written again` (and `; O left with another user's key`), or `user N's home: sealing it with their key stopped: WHY; again at their next log-in`.
- `taaj::session::make_home`: a home that is there is now given its user's key (`home_resealed`). Both log-ins (the console's login.rs and logind) give the user's files' key before they make the home, so the key is loaded by then. It is silent on a plain disk, with the key not loaded, and for a home an administrator gave another user's key; it logs `user N's home: its files are being sealed with their own key` when a re-seal begins. login.rs (MaK-WSL's) is not changed.

## Bugs

1. **The client read the two new answers one byte short** (found by user-keys64-test's first run: carl's home was sealed, fs said so, but login never said it began). `call_with` returns the payload's length, after the status byte, and I compared it as if it counted the status: `user_key_set` wanted 2 bytes of a 1-byte payload and always said false, and `remove_wiped` wanted 10 of 9 and would always have said "not wiped". Fixed in files.rs before the boots that passed; tfscrypt64-test's `rm --wipe` line shows the answer read right.
2. **My first crash test of the re-seal failed its own check** (found by the test): `taajfs::check` reads every block, and bob's file in carl's home was Damaged with bob's key not loaded. The re-seal was right; the check needed every user's key loaded (as fsck has on TheTaaJ, where a key absent is not damage only in a scrub). The test loads both keys.

## Tests

- **Host, all passed:**
  - `taajfs`: 415 + 24 + 22 + **12** (release).
    - tests/user_keys.rs, 4 new: `an_existing_home_is_sealed_with_its_users_key_a_file_a_step` (a file bigger than a chunk, a small inline one, an empty one, a subdirectory with a file, a symbolic link, bob's keyed directory, a file of bob's moved into her home; the home's key at once; the record hidden; times kept; the key's absence locks every 4 KiB of each file across a remount; the check clean; asked again, nothing written), `a_reseal_cut_at_any_write_leaves_each_file_whole_and_the_next_log_in_finishes_it` (a power cut at every write, then every third, of the whole re-seal: clean, every file whole whichever key it has, the next `reseal_begin` finishes it, then every block locked without the key), `a_reseal_is_refused_where_it_cannot_be_and_waits_for_a_key_let_go` (no key, a file, the root, user 0, another user's directory, a missing one, a volume without per-user keys; the key let go mid-walk: Locked, still owed, begun again to the end), `a_reseal_that_runs_out_of_room_leaves_the_file_as_it_was_for_the_next_try` (the disk full half way through the file: an error, the file still under the disk's key and whole, the volume clean after a remount; room made, the next try seals it).
    - volume.rs, 1 new: `a_wiped_removal_begun_leaves_the_wipe_owed_for_its_steps` (the removal and record now, the caller's hold kept, the record on disk for a crash, stepped to its end, no copy of the key; still reached by another name; refused when missing and in a clone). tests/sealed.rs: `delete_wiped_begin` on an encrypted volume is Sealed, nothing owed.
  - `fileserver`: 247 + 3 + 7 + **6**: nodes.rs `a_wiped_removal_is_answered_as_one_and_refused_for_an_open_file_or_a_directory` (Busy while open, IsDirectory, NotFound, the answer's bytes, the owed wipe stepped until no copy of the key; a plain REMOVE unchanged), the view test (NotPermitted through ann's view, her file kept); tests/user_keys.rs `an_existing_home_is_sealed_with_its_users_key_by_the_services_steps`, `a_reseal_stopped_by_a_log_out_is_begun_again_at_the_next_log_in`, `a_wiped_removal_on_an_encrypted_volume_says_it_only_removed`, and USER_KEY_SET on a full directory: NotEmpty for user 0, Locked for a user without their key.
  - `cargo check --release --bins` for TheTaaJ (user/): no warnings. `make idl-check`: passed.
- **Mutations, each made alone, its tests run, the file put back** (`/tmp` script on a copy of the tree, not committed); 19 made, all caught in the end:
  1. `reseal_begin` without the Locked check: caught (the refusals test);
  2. another user's directory not refused: caught;
  3. "done" deciding without the record (no resume): caught by the refusals and crash tests;
  4. the record not written: caught by the same;
  5. `reseal_step` without the Locked check: caught;
  6. the record's entry kept at the end: caught by three tests;
  7. a directory's entries not walked: caught by three;
  8. a subdirectory not given the key: caught;
  9. another user's file re-sealed too: **survived at first** (bob's only file was inside his own directory, which is skipped whole); a file of his moved into her home was added to the test, and it is caught;
  10. the key set but the data not written again: caught;
  11. the modified time not kept: caught;
  12. only the first 256 KiB written again: caught;
  13. `held_alone` not dropping the held tree on a failure: **survived at first** (no test failed half way through a file); the disk-full test was added, and it is caught: committed half, the file had her key with its later blocks still under the disk's, and the next try skipped it;
  14. `delete_wiped_begin`'s "still reached" without snapshots: caught;
  15. `DiskStore::remove_wiped` not beginning the wipe: caught;
  16. `user_key_set` not re-sealing a full directory: caught by three tests;
  17. a re-seal kept after its user's last log-out: caught;
  18. an open file wiped: caught;
  19. a wiped removal through a view: caught by the view test.
- **Boots (x86_64 under KVM, under the shared lock):** see the testing note.

## What is still missing

- **keyring import's own file, and keyd retiring a user's sealed key file,** still use a plain removal. Entry 1134 listed them with `rm --wipe`; this branch did `rm --wipe` only (the task's leftover). `keyring import ... FILE` then `rm --wipe FILE` is the way, or `keyring import NAME -` with no file at all.
- **`rm --wipe` from a user's session is refused** (NotPermitted through a view). On a disk with per-user keys a user's files are sealed with their key, and their free blocks hold nothing readable, so it is not needed there; on a plain disk it is an administrator's.
- **A re-seal writes each file again whole,** so a home of many GiB takes as long as copying it. Requests are answered between steps, but one file is one step: a file of several GiB holds the file service for as long as it takes to write it again (its commit too). Splitting a file over steps needs a file half under one key and half under another to be committed, which the crash rule here avoids; not done. A user who logs out stops it; it starts again at their next log-in, skipping what is done.
- **Old copies under the disk's key stay in freed blocks** until they are reused. The disk is encrypted, so they hold nothing readable without the disk's key, but someone with the disk's key (an administrator with a slot) could read a re-sealed file's old blocks until then. A wipe of an encrypted disk's free space is NotSupported (k184-rest-1); not done.
- **Snapshots** taken before the re-seal keep the files under the disk's key (a snapshot is read-only and is never re-sealed).

## Testing note

- **Host:** `cd taajfs && cargo test --release`, `cd fileserver && cargo test`.
- **Boots (x86_64 under KVM, each under the shared lock), both passed on this branch:**
  - `make user-keys64-test` (TheKernel's kernel64/scripts/user-keys-test.sh, on its k184-wipe-1): before the first boot, carl's home and a 1280-byte file are made on the host under the disk's key, and read back with it; `useradd carl` in the first boot does not give it his key (not empty). In the third, after bob, carl logs in: `[login] user 1002's home: its files are being sealed with their own key`, `[fs] user 1002's home sealed with their own key: 1 files written again`, his file read; afterwards `tfstool get` with the disk's key refuses it. Everything the test checked before passes as before.
  - `make tfscrypt64-test` (tools/tfscrypt-test.sh): a second key file put on the system disk twice (an older copy in freed blocks); in the key ring's boot, after `fstrim --wipe /`, `rm --wipe /other.key` says `removed; its bytes are being wiped`, and fs `the wipe a key file's removal owed is done: 2197 blocks written with zeroes`; afterwards none of the key's 32 bytes is anywhere on the disk image and the file is gone. Every boot of the test passes as before.
- **Not run:** AArch64's boots of either; `make test64` (the full test is MaK-WSL's).
- **By hand:** on a plain disk, as the root's shell: `write /k.key secret-bytes`, `rm --wipe /k.key` says removed and being wiped, and fs logs `the wipe a key file's removal owed is done`. On a disk with per-user keys, a home with files in it before the user's first log-in (made by an administrator): at the log-in, login logs `its files are being sealed with their own key`, fs logs `home sealed with their own key: N files written again`, and after the user logs out `tfstool get` with the disk's key alone refuses those files.
