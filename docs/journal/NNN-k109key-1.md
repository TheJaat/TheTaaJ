# The system disk stays open across a restart of the file service: its key kept in fs's hold (k109key-1: K109)

*Journal entry #NNN · TheJat-WSL, 2026-12-19. On mak-1222 (d6dec55d2), with k109-rest-1 (1a5c82606) merged first; TheKernel unchanged. Design (a) of k109-rest-1, built as MaK-WSL agreed (mailbox 448): "no file on the disk can point fs at another program while init keeps its hold; build volume.key as designed". Service files are built into init (services.rs, include!d by init.rs), a hold is keyed by its service's name, and it is served only on the hold channel init made for that service's process. MaK-WSL will add a guard on their side if services ever come from the disk.*

## Design

**Before.** fs held the unlocked system disk's master key in its own memory only. When fs ended - a crash, `service restart fs`, `service kill fs`, a resume's restart of the services that use a disk - init started it again, the disk was locked, every program's files answered Locked, and nothing worked until someone logged in again (843's Not done).

**Now.** fs keeps the key in its hold (K146) under `volume.key`, and a restarted fs opens the disk with it before it answers anything Locked.

- **What is kept:** 53 bytes, `taajfs::seal::VolumeKey`: a version byte (2), the volume id (16), the master key (32), and the volume's superblock generation (u32) when it was kept (step 2, below; version 1 had none). No handles.
- **When it is kept:** right after a log-in's password unlocks the disk (the Argon2id run), before the volume is mounted; and again after every commit that moved the generation (step 2).
- **At start** (fs finds a disk with user slots, `Mounted::Locked`): it asks its hold for `volume.key`.
  - Nothing kept (the first start of the machine): locked, as before. Nothing is said.
  - Kept: `fileserver::unlock::reopen` -> `Sealed::try_open_user_with_key`. If it opens, the disk is mounted and served at once: `[fs] the disk opened again with the key kept in fs's hold: no log-in asked (k109key-1)`. No Argon2id run (a few ms instead of seconds under emulation).
  - Kept but refused: said with the reason (never the key), the key forgotten (`hold.forget`), and fs starts locked and asks for a log-in, as before. Only a disk that could not be read keeps the key for the next try (since step 2 also when the slot block itself could not be read).
- **What the key must pass** (`try_open_user_with_key`) - stricter than a password's open:
  - its volume id is the disk's (else WrongKey: another disk);
  - the newest superblock's slot block is the one read (its BLAKE2b and generation);
  - the newest superblock's MAC holds under the key (else Damaged). A password's open falls back to the older superblock when the newest's MAC fails (TheJat-WSL 177, one rotten sector); the kept key never does, so it cannot open the older of the two superblocks. That alone did not stop an older state: a whole image of the same disk, copied earlier and written back, has superblocks whose MACs hold under the same master key (the review's finding, step 2). Since step 2 the newest superblock's generation must also be at least the one the key was kept at. The password decides then, as always;
  - then the same checks as a password's open: the superblock the MAC chose names that slot block, and the block's own MAC holds.
  - A disk made again (another master key for the same id), another disk, a disk with no user slots, bytes of another length or version: each refused, the device given back whole for the log-in.
- **When it is forgotten:**
  - the key refused, as above;
  - the volume the log-in unlocked cannot be mounted;
  - fs finds no encrypted disk: a plain volume, no disk, something else on it (`NoVolume::None`). A disk that cannot be read now (`NoVolume::Unknown`, a driver restarting) keeps it;
  - the machine stops: holds are in memory (keeper's), never on a disk;
  - init gives fs up (5 ends in 30 s): `let_go_of_hold` lets go of all of fs's hold.

  There is no "lock the disk" request (idl/files_unlock.idl has none): a disk unlocked stays unlocked until the machine stops, as before. So "the volume locked or unmounted" means these cases.
- **The key's copies in fs:**
  - `VolumeKey` wipes its master key when dropped (`Master`'s Drop, volatile writes).
  - fs sends the keeper protocol's KEEP and TAKE itself (`keep_key`, `reopen_kept`), from stack buffers it wipes with volatile writes once sent or tried, rather than through `Hold::keep`/`take`, whose message `Vec` and reply buffer are not wiped. The protocol is the same (abi::keeper). Since step 2, every answer waiting on the hold's channel is read and wiped before each TAKE (below).
  - The opened volume holds the master key for as long as it is mounted, as before (a slot change wraps it).
  - The key is never printed: `VolumeKey` has no Debug, and every line says only why a key was refused.
- **Who can reach it:** only fs's own process, on the hold channel init made for it (`held.fs.volume.key`). The restarted fs is the same program from the kernel image, with the same grants. /tmp's service is the same program but has its own hold (`held.tmp.`), and never finds a locked disk.

**Not changed:** init.rs and keeper.rs (MaK-WSL's). The client side only: `taaj::hold` (this side's file, `git log`: The-Jat only; step 2 changes it) and the hold's channel.

## What changed

- **TaajFS** (`taajfs/src/seal.rs`):
  - `VolumeKey` (public): `volume_id`, `generation`, `write` into 53 bytes, `read` from them (None for another length or version). Wiped when dropped.
  - `Sealed::volume_key`: the key of an opened volume with user slots (None without).
  - `Sealed::try_open_user_with_key`: the open above, the device given back with the error.
  - `try_open_user` split, unchanged in what it does: `read_slot_copy` (the superblocks and the slot block the newest readable one names, before any key) and `open_user_with_master` (the rest once the master key is known; `fallback` false for the kept key).
- **fileserver** (`fileserver/src/unlock.rs`): `KEPT_KEY` ("volume.key"), `reopen` (the key's bytes tried; `NotReopened { why, forget }`), `key_to_keep`.
- **fs** (`user/src/bin/fs.rs`): the key kept after an unlock, tried at start, forgotten as above; `mount_unlocked` shared by both opens.
- **Boot test** `tools/crypt-restart-test.sh`, `make crypt-restart64-test` and `make aarch64-crypt-restart-test` (in TEST64_PARTS):
  - **first boot:** the disk locked; ann's password unlocks it. `cat /welcome`, a file written. `service restart fs`: fs opens the disk with the kept key, no log-in asked; files read, one written. `service kill fs` (a crash): the same. poweroff.
  - **second boot - the hold emptied** (it goes with the machine): the disk locked again, no key tried; a wrong password refused, ann's unlocks; the files written after the restart and after the kill are there.
  - **here:** `tfstool fsck` with ann's password clean; killed.txt read back; no password in either log.

## Step 2: after an independent security review

The review found no bug in what step 1 claimed within one image, and three things to fix:

1. **A whole image written back** (rollback). Someone who can write the disk copies it at T1, writes the copy back while the machine runs, and makes fs restart. The copy's newest superblock MACs under the unchanged master key, so step 1 reopened it with no log-in - an older state, files deleted since back, slot changes since undone (a removed user's slot back, though only with their old password). Step 1's journal said "cannot open an older state", true only of the two superblocks of one image.
   - **Fix:** `VolumeKey` version 2 carries the superblock generation. `Sealed` tracks the newest generation it opened or wrote (`Sealed::generation`, set when a superblock write succeeds). `try_open_user_with_key` refuses a disk whose newest superblock (MAC-checked) is older: `Damaged("the disk is older than the key kept: an earlier copy of it")`, the key forgotten, a password asked.
   - **Kept again after commits, not only at the unlock:** with the unlock's generation alone as a floor, an image copied after the log-in would still open. So fs keeps the key again whenever a commit moved the generation: `serve::Extra::between`, a new hook called at the top of the serve loop (after every group of requests and every commit on its own), which `Unlocked` uses. Cheap enough to do every time: a KEEP is one message of 59 bytes with no answer, and it goes only after a commit, which is at least two disk writes and a flush. The floor is then the last commit's: only an image of the current state opens - which is no rollback.
   - Left: an attacker who can write the disk while it runs can still damage it, and a user's password still opens an old image (as before K109's keep): that is what the slot block's own rollback check (entry 842) and the superblock generations are for, not the kept key.
2. **A late TAKE answer read as the next one's.** The keeper protocol has no request ids. An answer that came after `receive_until` gave up (10 s), or after an fs was killed waiting, stays on the hold's channel, and the next TAKE read it: out of step from then on, and the key's bytes could land in `Hold::take`'s unwiped `to_vec()` as another name's (SERVED, REFUSED).
   - **Fix:** every message waiting is read and dropped before each TAKE: in fs (`drain_hold`, its buffer wiped, before its own TAKE of the key and before each `Hold::take`), and in `Hold::take` and `Hold::list` themselves (`Hold::drain`), for every service. init sends nothing on a hold's channel but answers to TAKE and LIST, so nothing else is lost.
3. **A slot block that could not be read was called damage.** `read_slot_copy` skipped a copy it could not read and went on to the older superblock's, ending in Damaged - which forgot the key, though step 1 said a read error keeps it.
   - **Fix:** a read error is kept: with no copy found, `OpenError::Device`; with the kept key, when the newest superblock's copy was the one not read, Device too (the key kept for the next start). A password's open that found the older copy still opens with it, as before.

Also from the review, noted, not changed:
- **`Sealed` has no Drop:** its `data_key` and `super_key` (and the users' data keys, K184) are not wiped when a volume is dropped (code from before K109; the master key in `Users` is). Proposed: a Drop for `Sealed` wiping `data_key`, `super_key` and each `user_keys` value with volatile writes - a few lines in taajfs/src/seal.rs, for a later step (it touches every encrypted volume's teardown, so it wants its own tests).
- The boot test now also looks for the password in `tfstool fsck`'s log.

## Bugs

1. **The boot test's first run failed on a line of another service** (found by its first run, x86_64).
   - Evidence: `FAIL: build/crypt-restart64.log.first: something failed`, the log's `[init] swapd ended (code 2) 5 times in 30 s - giving up on it`. Everything of fs passed: both "opened again" lines, the files read.
   - Cause: the test's "nothing failed" pattern had `giving up on`, any service's. swapd gives up on a test disk with no swap - crypt-root-test does not look for that line.
   - Fix: the pattern is `\[init\] fs ended .* giving up`: fs given up is what this test must not see.
   - Proof: the second run passed.

2. **AArch64's boot test failed on a prompt sharing fs's line** (found by the test's first AArch64 run, step 2).
   - Evidence: `FAIL: ... fs did not open the disk with its kept key after the restart and after the kill`, while the log has both lines - the first as `taaj:/> [fs] the disk opened again with the key kept in fs's hold: no log-in asked (k109key-1)`: at the serial console the shell's prompt and fs's line share one line.
   - Cause: the test counted `^\[fs\] the disk opened again`, anchored at the line's start.
   - Fix: not anchored.
   - Proof: the rerun (testing note).

## Not done

- **A boot that empties the hold while the machine runs.** The only way today is init giving fs up (5 ends in 30 s), after which nothing can start fs again from a shell: `service` is a program on the disk, which fs serves, and a copy in /tmp is not signed (K106) and runs with no names. So the negative case on a boot is the hold emptied by a power-off (the second boot), and the refusals of a wrong, stale or foreign key are host tests (below).
- **The key's copies outside fs** are init's and keeper's: init's `serve_hold` message buffer and keeper's kept `Vec` are not wiped when a key is replaced or forgotten (they are freed, and the heap reuses them). Proposed to MaK-WSL, not changed here (their files):
  ```diff
  --- user/src/bin/keeper.rs (serve)
  -            if let Some(at) = kept.iter().position(|(kept, _, _)| kept == name) {
  -                for (handle, _) in kept.swap_remove(at).2 {
  +            if let Some(at) = kept.iter().position(|(kept, _, _)| kept == name) {
  +                let (_, mut old, handles) = kept.swap_remove(at);
  +                wipe(&mut old);
  +                for (handle, _) in handles {
  (the same in FORGET; in TAKE, `wipe(&mut reply)` after the send; `wipe(&mut message)` at serve's end)
  --- user/src/bin/init.rs (serve_hold, Keeper::take)
  +    // after the match: wipe(&mut message), and the TAKE reply Vec and Keeper::take's reply buffer once sent
  ```
  with `wipe` as fs's (volatile writes, then a compiler fence).
- **Per-user keys (K184)** loaded for a session are not kept: a session's own key comes back from keyd at its next start, as before. A restarted fs serves the disk's own blocks at once; a user's home sealed with their key waits for that.
- **A "lock the disk now" request** (forget the key and lock the running volume) does not exist; not asked for.
- **Step 2's fix 2 (stale TAKE answers) has no test of its own:** it is a loop over the kernel's receive, which no host test reaches, and a boot cannot make init answer late on purpose. It runs in every boot (each TAKE of fs's and `Hold::take`'s), and crypt-restart's boots pass through it; no mutation was run for it.

## Testing note

- **Host:**
  - `cd taajfs && cargo test`: 385 + 23 + **20** + 8, all passed. 3 new in `tests/slots.rs`:
    - `a_kept_key_opens_the_disk_again_with_no_password_and_its_slots_still_change`: opened with the key, a file read; slots added and removed after it, each user's password as it should be; the key still opens after a password change and a user removed (the master key is the same); the key nowhere on the disk.
    - `a_kept_key_that_is_not_this_disks_is_refused_and_the_device_given_back`: another master key (Damaged), another disk's id (WrongKey), the device given back and opened by the password; bytes too short, too long, another version, none; a disk with no user slots (no key to keep, NotEncrypted).
    - `a_kept_key_never_opens_an_older_state_where_a_password_would_fall_back`: the newest superblock's MAC broken - with the two superblocks naming two copies, and naming one - a password opens the older state, the key does not; the newest's slot block changed: refused.
  - `cd fileserver && cargo test`: **213** + 3, passed. New: `the_key_kept_after_an_unlock_opens_the_disk_again_and_nothing_else_does` (one Argon2id run in all; reopened, a file read, a slot added; four wrong things kept, each refused and forgotten, the device back; then a log-in).
  - `cd tools/tfstool-rs && cargo test`: 12 + 7, passed (it opens with `try_open_user`, now split).
  - clippy on taajfs and fileserver: nothing in the changed code.
- **Mutations** (each made, the tests run, then the file put back):
  1. the newest superblock's MAC not checked under the key: caught by `a_kept_key_never_opens_an_older_state_...` (the case where both superblocks name one copy - the first version of the test had only the two-copies case, which the binding check catches anyway, so that case was added);
  2. the volume id not compared: caught by `a_kept_key_that_is_not_this_disks_...`;
  3. `VolumeKey::read` taking any version: caught by the same;
  4. `reopen` keeping a key that is Damaged: caught by fileserver's test.
- **Boot:** `make crypt-restart64-test`, x86_64 under KVM, 2026-12-19, passed (the second run; bug 1 for the first). The unlock took 202 ms; after `service restart fs` and after `service kill fs`, fs said "opened again" and was ready in 2.7 to 3.9 ms of mounting, no log-in asked (one `[login] the disk is locked` line in the whole boot), and the files were read and written. The second boot asked again.
- **Step 2 (after the review):**
  - `cd taajfs && cargo test`: 385 + 23 + **22** + 8, passed. New: `a_whole_image_copied_before_the_key_was_kept_and_written_back_is_refused` (an image from before the key was kept refused, the password opens it; the image as kept and newer open; a key taken after another commit refuses the image of the first keep) and `a_slot_block_that_cannot_be_read_is_a_disk_error_not_damage` (the newest copy unreadable: Device with the key; both copies gone, one unreadable: Device for a password too; readable again: opens). fileserver 213 + 3, tfstool 12 + 7: passed.
  - Mutations: the generation floor not checked - caught by the image test; `Sealed::generation` not moved by superblock writes - caught by the same (the re-kept key's generation); a read error skipped as before - caught by the read-error test. Fix 2: none (above).
  - Boot: `make crypt-restart64-test`, x86_64 under KVM, passed again with step 2 (both "opened again" lines; the key kept again after commits, no "could not be kept"; the fsck log has no password).
  - Boot: `make aarch64-crypt-restart-test` (TCG): the first run failed (bug 2) with the feature working - the unlock took 1488 ms, and fs reopened the disk with the kept key after the restart and after the kill (mounted in 25 and 21 ms). The rerun passed.
- **Not run:** `make test64`.
- `python3 -I tools/ready-check.py` (ready), `journal-check.py` and `lanes-check.py`: passed.
