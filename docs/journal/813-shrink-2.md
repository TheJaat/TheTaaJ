# Shrinking an encrypted TaajFS volume: its seal tree moved inside the old end (shrink-2, J118)

*Journal entry #813 · shrink-2, written on TheJat-WSL, 2026-12-12. J118's rest, after shrink-1 (which refused encrypted volumes). Based on `shrink-1`. TaajFS version and crypto version unchanged; TheKernel unchanged (86788af).*

## Why

shrink-1 made a mounted volume smaller over blocks in use, but refused encrypted volumes (K184): "its seal tree is past its last block, and moving it is not done". An encrypted volume's seal tree (the nonce and tag of every block, in leaves and nodes, each with two places and two copies) lives in a region that starts at the volume's last block. A smaller volume needs that region to start at the new end. The region also has to be written so that a power cut at any write leaves the old size with the old tree or the new size with the new one.

## What it is

**1. A new seal tree, written before the switch (`taajfs/src/seal.rs`).** `Sealed` gets `shrink_to(total)` and `shrink_limit()`.
- `shrink_to` records the size the volume is being made. It does not write anything.
- When the volume writes a superblock of that size, `write_moved_tree` builds a whole new tree for it:
  - the leaves of the blocks that remain, as they are now (dirty ones included);
  - the seals of blocks past the new end, cleared;
  - every node above, made again.
- That tree is written to the region just after the new end, in all its copies, each piece in its first place, then flushed. Only then is the superblock written. Its MAC'd crypto header names the new shape and root.
- A superblock of the old size still writes as before. One of any other size is refused.
- If the write fails, the mount takes the old tree back unchanged, so the next commit (at the old size) writes it as it would have.

**2. Where the new tree may go.** It must lie between the new end and the old one, where nothing the committed tree reaches is:
- the volume's blocks are below the new end;
- the old seal tree is after the old end.

`shrink_limit` is the biggest size whose tree fits there: `volume_blocks` as if the device ended at the old end. A volume can therefore only be made smaller by at least its tree's size, about 3%: 7932 blocks shrink to 7680 or fewer. The region's start stays the volume's size, as the header has always said, so the on-disk format does not change.

**3. The volume (`taajfs/src/volume.rs`).**
- `resize` on an encrypted volume:
  - growing is refused (`Error::Encrypted`, as before);
  - shrinking past the device's limit is refused with the new `Error::SealRoom(most)`, before anything moves.
- `resize_now` then:
  - moves blocks past the end below it (shrink-1's `move_below`), the free map included (see 4);
  - tells the device (`BlockDevice::shrink_own`);
  - commits the new size, which is the switch.
- A cut can leave the volume in three states:
  - the old size, nothing moved;
  - the old size, everything below the new end (old tree);
  - the new size with the new tree.

**4. The free map stays below the new end.** The new tree is written over blocks the committed state must not use. After the move, those are free, except the free map. Two changes cover it:
- `write_map_blocks` now keeps an old chunk only if it is below the allocation ceiling as well as the end.
- `move_below` commits when the map is past the limit, even if no tree block moved.

This matters only to an encrypted volume (`resize_now` asks for the move when `map_past`). A plain volume's shrink rewrites the map at the new size anyway.

**5. `BlockDevice`** has two new defaulted methods:
- `shrinks_to()`: None, meaning any size;
- `shrink_own(total)`: does nothing.

`Sealed`, `Cache` and tfstool's `Disk` pass them on.

**6. tfstool.** `tfstool --key-file KEY shrink IMAGE BLOCKS`:
- checks the volume, shrinks it, and cuts the image to the volume plus its new seal tree (`Sealed::device_end`);
- without the key, it says to give it;
- growing an encrypted volume is refused.

**7. Online.**
- RESIZE with `RESIZE_SMALLER` reaches the encrypted volume through mnt.
- `SealRoom` is BadRequest.
- `shrinkfs` says "not smaller than the volume (encrypted: not by enough for its seal tree to move inside the old end)".
- shrinkfs's manifest now `uses mnt`, so `shrinkfs /mnt N` reaches mnt's service.

**8. Volumes with copies (version 16)** shrink as shrink-1 made them: the copies are dropped, the volume is moved and shrunk, and the copies are made again at their new places. That was already "re-pairing". Nothing new was needed for encrypted ones beyond item 1, and the test below covers it.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When the tree is written | Inside the superblock write of the new size, from the leaves as they are then | Before the commit, from the committed leaves: the commit's own data writes (the free map) would change seals after, needing a second tree kept in step |
| Where | Between the new end and the old: the region starts at the volume's size, as the format always said | After the old region, or anywhere named by the header: lets small shrinks through, but the region's start would no longer be the size, and older builds would call such a volume damaged |
| Small shrinks | Refused with the most it may be made (`SealRoom`) | Two steps through a temporary place: the device has no spare room past the old region (mkfs fills it) |
| The switch | One superblock: size, region, shape and root together under the MAC | A tree switch commit before the size commit: between them a superblock would name a tree that does not cover the size |
| The old tree's places | Left as they are, never written again | Cleared: a write for nothing, and TRIM is off on encrypted volumes anyway |
| Grow | Still refused | Needs room past the region, which mkfs gives to the volume; its own step |

## Bugs

1. **The free map could sit where the new tree goes.** Found while designing: `write_map_blocks` kept an old chunk "inside" the volume by the old end, even during the move with a ceiling. Writing the new tree over it before the switch would have left a cut at the old size with a damaged map. Fix: chunks are kept only below the ceiling too, and the move commits if the map is past the limit. Proof: the encrypted cut test (each cut mounts, reads every file, and some write and shrink again with a clean check).
2. **A shrink of a volume with nothing past the end skipped the move,** and with it the map's move. Fix as above (`map_past`).

## How I checked it

**Host:**
- `cd taajfs && cargo test`: 302 unit tests, 16 encrypted. New:
  - **`an_encrypted_volume_shrinks_its_seal_tree_moved_inside_the_old_end`:**
    - too little smaller is `SealRoom`, and growing is refused;
    - shrunk 1980 → 1200 over a file past the end;
    - the new tree's pieces (every copy) all lie between the new end and the old;
    - a scrub of the seal tree mends and loses nothing;
    - every file and the snapshot read as before, a file written after, a fsck clean;
    - a wrong key is refused (`WrongKey`) before anything is read;
    - shrunk again from the new size.
  - **`a_cut_at_every_write_of_an_encrypted_shrink_leaves_the_old_size_or_the_new`:** a cut after each of the shrink's 82 writes, the root switch included.
    - Every cut leaves 1980 or 1200 blocks, and everything reads as before.
    - Every 16th cut and the last few are mounted, written on, shrunk again, and checked clean.
  - **`an_encrypted_volume_with_copies_or_one_seal_copy_shrinks_too`:**
    - with metadata copies: shrunk, the copies made again, clean;
    - through a `Cache` (the file service's way), shrunk again with writes held in the cache;
    - a volume with one copy of its seal tree (crypto version 1) shrinks and stays version 1.
  - `what_an_encrypted_volume_does_not_do_it_says` now expects a grow to be refused.
- `cd fileserver && cargo test`: 122 pass.
- `cd tools/tfstool-rs && cargo test`: 16 pass. New: `an_encrypted_volume_shrinks_with_its_key_and_its_image_keeps_the_seal_tree`.
  - Refused without the key, refused to grow, and refused by too little; the image is unchanged after each.
  - Shrunk to 1000; the image is cut to the volume plus its tree.
  - The file past the end reads back; fsck is clean; another key opens nothing.
- Coverage (`tools/coverage.py`): taajfs 95.1% (floor 95; of the lines added here only `SealRoom`'s message is not run), fileserver 88.9% (floor 88).
- `make unsafe-check` passes (no unsafe added).

**Boots, one at a time under the lock:**
- `make shrink64-test` passed: shrink-1's boot, then a second boot on two CPUs.
  - **Setup here:** an encrypted volume of 8192 blocks made with the key ring's slot (`--encrypt=keyd:disk`), a filler of 6000 blocks, `high` after it, the filler removed.
  - **There:** the key ring unlocked from a passphrase, the key imported, mnt mounts it, then `shrinkfs /mnt 7912`, `shrinkfs /mnt 4096`, `wc`, write, cat:
  ```
  [mnt] ready: install.disk's encrypted TaajFS at sectors 0 to 65535, 7932 blocks, TRIM off, key keyd's, at /mnt
  shrinkfs: /mnt: 7912 blocks is not smaller than the volume (encrypted: not by enough for its seal tree to move inside the old end)
  [mnt] the volume shrunk: 7932 -> 4096 blocks
  shrinkfs: /mnt: 7932 -> 4096 blocks
  /mnt/high: 2000 lines, 16000 words, 68893 bytes
  written after the encrypted shrink
  ```
  - **Here again:**
    - with the key: the live superblock says 4096, high and after.txt are as written, and fsck is clean;
    - without the key, tfstool refuses, and another key opens none of the slots;
    - neither file's text is on the disk in the clear.
- `make aarch64-shrink-test` passed: the same lines on AArch64, two CPUs.
- Also passed: `tfscrypt64-test` and `aarch64-tfscrypt-test` (all four of tfs-crypt's boots, `Sealed`'s superblock write now dispatching), `fstools64-test`, `boot64-test` (with `-o smp64-test`) and `aarch64-test`. Logs in ~/.cache/shrink-2.

## Not done

- **A shrink by less than the seal tree's size (about 3%) is refused.** The new tree must fit between the new end and the old one. An image made by tfstool has no room after its region. A two-step shrink, or a region placed elsewhere and named by the header, would lift this, but older builds would then read such a volume as damaged.
- **Growing an encrypted volume** is still refused: the region would have to move out first, into room the device may not have.
- **The fallback slot after a shrink.** Writing the new tree overwrites blocks between the new and the old end, and the tree from before the move (two commits back) used them. If the newest superblock's MAC failed after a shrink, the slot left is the move's commit, which is sound. If both failed, nothing is older. The same holds for any two commits.
- **The old region is left on the disk** past the new tree, sealed and unreachable (no key opens it without the old superblock's root). tfstool cuts an image to the new length. A disk or partition stays its size.

## Testing note

- `cd taajfs && cargo test --test sealed shrink`: the three encrypted shrink tests (the cut test, about 80 cuts, takes under a second in release).
- `make shrink64-test` / `make aarch64-shrink-test`: two boots each on two CPUs, the second the encrypted shrink with keyd. A few minutes.
- By hand: `tfstool --key-file K mkfs v.img 8192 --encrypt`, fill it, `tfstool --key-file K shrink v.img 4096`, `tfstool --key-file K fsck v.img`.
