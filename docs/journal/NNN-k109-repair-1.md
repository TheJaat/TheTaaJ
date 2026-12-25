# K109's last two leftovers: fsck repairs the user slot block, and an unlock with no memory for Argon2id says so (k109-repair-1)

*Journal entry · TheJat-WSL, 2026-12-25. On origin/main (831046758); TheKernel unchanged (e5ffca9). TheTaaJ only: taajfs (seal, device, cache, volume, tests/slots.rs), tools/tfstool-rs (fsck, sealed, main), crypto (argon2, audited, lib, tests/vectors.rs), fileserver/src/unlock.rs, user/src/sealed.rs and fs.rs (a comment), idl/files_unlock.idl (one status's words, so its generated docs/protocols, header and Rust), tools/crypt-restart-test.sh, docs/design/disk-encryption.md, K109's row.*

## Step 0: what was left, and where it already was

Nothing may be built twice (the user: "I don't want the rework"), so first what main and every K109 branch hold:

- **K109's row (era-18.md)** left two things: "fsck does not repair the slot block; during a run the 64 MiB are fs's, and without them the unlock is refused."
- **The branches:** `k109-1`, `k109-2`, `k109-design-1`, `k109-rest-1` and `k109key-1` are all merged into main (`git merge-base --is-ancestor`). No other branch (`git branch -r`, every name with k109, crypt, repair or wipe) touches the slot block's repair or Argon2id's memory.
- **The journal:** entry 1121 (k109-rest-1) made fsck *check* the slot block and said in its Not done: "fsck does not repair the slot block. No copy can be made without the key, and with the key a slot change writes a new copy anyway." It measured that the 64 MiB are given back after each run, and left "the 64 MiB during a run" as it was. Entry 1122 (k109key-1) did the key kept across an fs restart. Neither started either leftover.

So both leftovers were not done anywhere, and this branch does them from main.

## Why

1. **The repair.** fsck finds a damaged slot block copy, but `--repair` only said "not repaired: the user slot block (fsck does not write it)" and exited 2. A copy the older superblock names is the fallback when the newest superblock goes bad (entry 1121, mail 177): once it is damaged the disk has no fallback left, and nothing put it right but a slot change made for some other reason.
2. **The 64 MiB.** The row's leftover as written: if fs's limit or the machine has no 64 MiB at the moment of a log-in, the unlock is refused as a wrong password. Reading the code for it found more:
   - the memory was taken with `vec![...; blocks]`, whose failure panics: fs would end mid-unlock, not refuse it;
   - the zeros `taaj::sealed::derive` gave on any error were used by `lock::add_slot` too (useradd, passwd), so an error there would have wrapped the disk's master key under all zeros: a key anyone who has the disk knows. Only reachable if Argon2id returned an error; with bounded costs it could not before, but a memory error that returns (below) would have reached it.

## What changed

**fsck's repair of the slot block (taajfs, tfstool).**
- `Sealed::rewrite_user_slots`: the slot block marked to be written again, from the slots this open holds (the copy the newest sound superblock names). The next commits write it by the rule every slot change follows (`write_slot_block`):
  - if the other superblock names another copy than the newest (an older generation, a copy damaged since, a binding that does not read), the first commit writes only that superblock, naming the newest copy; the second writes a new copy at the place neither then names;
  - if both name one copy, one commit.
  - Afterwards both superblocks are this open's writing, and both copies they name are sound.
- `BlockDevice` has three new default methods, `rewrite_own_slots`, `own_slots_pending` and `check_own_slots`, as `scrub_own` and `shrink_own` are: Sealed gives them, the block cache and tfstool's `Disk` pass them on, every other device says false or None.
- `Volume::rewrite_user_slots`: the device asked, then commits of the superblock until written, two at most. False, and nothing written, on a volume with no slot block.
- `tfstool fsck --repair` with `--user NAME --password-file FILE`:
  - the volume repaired first, if it needs it; then, on a volume now sound, the slot block written again and checked again (MACs too);
  - its lines: `fsck: repaired: the user slot block written again at both its places (generation N the newest)`, `fsck: user slots checked again:`, the slot block's lines, `fsck: the slot block clean`;
  - the exit status is 1 (problems found and repaired), as for the volume's own repairs; 2 if the check after still finds a problem.
- With no user, `--repair` still repairs nothing (exit 2), and now says why: `fsck: not repaired or upgraded: that needs the volume opened (--user NAME --password-file FILE)`. Each copy and each superblock carries a MAC under the volume's key.
- `--upgrade` is refused while the slot block has problems, as before; with `--repair` too, it runs after the slot block is mended.

**What the repair cannot mend:** the newest superblock's own copy damaged while that superblock's MAC holds. No password opens such a disk (the fallback covers a newest superblock gone bad, not its copy), so nothing can write it. Said in docs/design/disk-encryption.md.

**The 64 MiB (crypto, fileserver, fs).**
- `crypto::Error::Memory`, new. Argon2id, ours and the audited one (Monocypher's work area), takes its memory with `try_reserve_exact`: Memory if it cannot be had, nothing computed, the tag untouched. Nothing outside crypto matches on `Error` exhaustively.
- `taaj::sealed::derive` returns `Option<[u8; 32]>`: None if Argon2id failed.
- `fileserver::unlock`:
  - a new status, **MEMORY (11)**: "no memory for the password's check just now (64 MiB): try again";
  - `unlock`: a run with no memory, for a real slot or an unknown name alike, is MEMORY. That holds whatever the open made of the zeros put in the run's place: even a slot made under the zeros does not open the disk;
  - `add_slot`: no memory is MEMORY, and nothing is written.
- The log-in (MaK-WSL's login.rs, not changed) already answers an unknown status with `lock::describe`: "The disk could not be unlocked: no memory for the password's check just now (64 MiB): try again." It waits before asking again, as for every refusal. useradd and passwd say the same through their existing `lock::describe` lines.
- idl/files_unlock.idl names status 11; `make idl` wrote docs/protocols/files_unlock.md, the header and protocols/src from it. No layout changed.

**What this does not do:** make the 64 MiB always there. A run still needs them for its length. What changed is what happens when they are not: a clear answer and nothing opened, where fs used to end mid-unlock.

## Bugs

1. **A slot change on Argon2id's error path would have wrapped the master key under all zeros** (found reading the code for this item, before any change). `taaj::sealed::derive` turned every Argon2id error into zeros "which open nothing". That is true for an unlock, but `lock::add_slot` took the same zeros as the wrap key and wrote the slot. It was not reachable with bounded costs, since the memory's failure panicked first. With Argon2id now returning Memory, it would have been. Fixed: `derive` says None, `add_slot` answers MEMORY and writes nothing. Test: `a_slot_change_with_no_memory_writes_nothing`.
2. **An unlock short of memory ended fs** (found reading crypto's argon2): `vec!`'s allocation failure panics in a no_std program, so fs died mid-unlock, and init started it again locked. Fixed by `try_reserve_exact` in both suites. Test: `refusals` asks for 4 TiB from each suite and gets Memory, the tag unchanged.
3. **My first tfstool test of the repair failed on the shrunk image it reused** (found by the test): after `shrink` the older superblock is from before the resize, and its copy's place is past the cut image's end ("index out of bounds" reading it). The test now makes a slot change first, so both superblocks are from after the shrink.

## Tests

- **Host, all passed:**
  - `taajfs`: 414 + 24 + **26** + 8 (tests/slots.rs: 4 new):
    - `fsck_repair_writes_the_slot_block_again_from_each_damage_a_password_still_opens`: a sound disk (two commits, and one when both superblocks name one copy), and five damages: the older copy's byte changed, put under another key with its hash forged, zeroed; the older superblock's binding unreadable; the older superblock naming a newer copy. Each is found before and clean after, with no key and with it. Every password opens the disk, the volume checks clean, the file is whole, and the newest copy is a new generation.
    - `a_cut_at_any_write_of_a_slot_repair_leaves_a_disk_every_password_opens`: a power cut at every write of the repair. Every password opens the disk, the volume is clean, and the cuts after the end leave it fully repaired.
    - `a_repair_through_the_block_cache_reaches_the_slot_block` (the file service's stack);
    - `a_repair_of_a_disk_with_no_slot_block_writes_nothing` (a key-file volume, a plain one).
  - `tools/tfstool-rs`: 19 + 12. The fsck test now also covers:
    - a repair refused with no key, nothing written;
    - repaired with bob's key: exit 1, the slot block clean after, bob and ann opening it, the file whole;
    - an upgrade refused while the slot block has problems;
    - a repair with an upgrade.

    The command-line test damages the older copy of a real image: found with no key and with bob's password, repaired with his, clean after with no key and with it.
  - `fileserver`: 248 + 3 + 7; 2 new in unlock.rs (`a_run_with_no_memory_is_memory_never_wrong_and_opens_nothing`, `a_slot_change_with_no_memory_writes_nothing`).
  - `crypto --features audited`: every suite passes; `refusals` gained the Memory case for both suites.
  - `keyring` 38 and `users` 30: unchanged, built on the changed crypto.
  - `cargo check --release --bin fs --bin shell --bin mnt` for TheTaaJ: no warnings.
- **Mutations, each made alone, its tests run, the file put back** (`/tmp` script, not committed); 13 of 14 caught:
  1. `rewrite_user_slots` not marking the block dirty: caught by the repair test;
  2. `Volume::rewrite_user_slots` committing once only: caught by the repair test (the two-commit case);
  3. the device's "no slot block" ignored: caught by the no-slot-block test;
  4. the cache not passing `rewrite_own_slots` on: caught by the cache test;
  5. Sealed's `check_own_slots` saying None: caught by tfstool's fsck test;
  6. fsck mending the slot block with the volume still unsound after its repair: **survived**. No test volume is left with problems by `taajfs::check::repair`, so the guard is never reached. It is kept: without it, a volume that does not mount would lose the device in the mount;
  7. fsck not mending the slot block: caught;
  8. a clean check after the repair still exiting 2: caught;
  9. an upgrade with the slot block unsound: survived at first; a test of an upgrade asked without a repair was added, and it is caught;
  10. an open that succeeded after a run with no memory let through: caught;
  11. a failed open after no memory answered as the open says (WRONG): caught;
  12. `add_slot` wrapping under zeros on no memory (the old way): caught;
  13. and 14. ours' and the audited Argon2id's no memory said as Parameters: caught by both suites' `refusals`.
- **Boots (x86_64 under KVM, under the shared lock), on this branch, 2026-12-25, both passed:**
  - `make crypt-restart64-test` with its new host step and third boot (below). The repair log: superblock B's copy at 8182 (generation 1) found damaged with no key and with ann's password; repaired in two commits (the volume's generation 395 to 397), A then naming a new copy at 8182 (generation 3) and B the copy at 8183 (generation 2); clean after with no key and with the password. The third boot: `a log-in unlocked the disk (in 239 ms)`, the file read, no slot block line from fs.
  - `make crypt-root64-test`: four boots; the disk locked until a log-in, a wrong password and an unknown name refused alike, each user's password unlocking it, slots kept with the users (useradd, userdel: `add_slot` through the changed `derive`), a damaged slot block refused.

## What is still missing

- **The 64 MiB are still needed for the run's length.** A machine that cannot spare them at a log-in now gets a clear answer and a retry, not an unlock. Reserving them at fs's start would hold 64 MiB for the whole uptime, which entry 1121 measured as given back today. Not done.
- **No boot runs an unlock short of memory:** fs has no memory limit in fs.service to lower for a test, and the machine's whole memory would have to be used up. The MEMORY path is tested on the host only.
- **The newest copy damaged under a sound superblock** cannot be repaired (above).
- **fsck mutation 6** (above) has no test that reaches it.
- The log-in waits after a MEMORY answer as after any refusal, doubling the wait each time. That is login.rs, MaK-WSL's, and was not changed.

## Testing note

- **Host:** `cd taajfs && cargo test`, `cd tools/tfstool-rs && cargo test` (needs `make crypto-c-host` first), `cd fileserver && cargo test`, `cd crypto && cargo test --features audited`.
- **Boots:** `make crypt-restart64-test` gained a host step and a third boot (tools/crypt-restart-test.sh):
  - after the two boots, `tfstool slot-add` gives bob a slot, so the older superblock names a copy of its own;
  - that copy has one byte changed;
  - fsck finds it with no key (1) and refuses to repair it (2); fsck with ann's password finds it (1) and repairs it (1); then it is clean with no key and with the password (0);
  - a third boot unlocks the repaired disk with ann's password and reads a file written in the first.

  `make crypt-root64-test`: the unlock through the changed `derive` and `lock::unlock`: a wrong password refused, the right one unlocking, slots added and removed.
- **By hand:** on an encrypted install, `tfstool fsck IMAGE --user NAME --password-file FILE --repair` on a copy of the disk whose older slot block copy is damaged (fsck with no key says where it is): exit 1, then clean.
- **Not run:** AArch64's crypt-restart (the host step is the same script; the change on TheTaaJ is the unlock's error path, the same code on both); `make test64` (the full test is MaK-WSL's).
