# Growing an encrypted TaajFS volume (grow-crypt-1, J118)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-17. On `rows-true-5`. The kernel is unchanged. Told to MaK-WSL first (mailbox 243).*

## Why

J118 grew and shrank plain volumes offline and online (entries 474, 481, 812). shrink-2 (entry 813) shrank an encrypted one. Growing an encrypted volume was the one part left: tfstool and the file service refused it, because an encrypted volume's seal tree sits right after its last block, where the grown volume's new blocks go.

## How it works

The seal tree for the new size is written **past the old tree's last place**, not over it. shrink-2's `write_moved_tree` does the writing, so a grow is the same steps as a shrink, in the other direction:

1. The new tree's leaves and nodes are written to their places after the new end. Leaves the old tree had are copied. Leaves past it start empty, and are never read from places the old tree never had.
2. The superblock that switches to the new size goes last. A cut at any write before it leaves the old volume, whose tree was not touched. A cut after it leaves the new one.
3. While the grow's commit runs, the volume's `ceiling` keeps every allocation below the old end. Nothing is put into blocks the old tree still covers.

The smallest grow is therefore the one whose new tree starts just past the old tree's end (`Sealed::grow_least`). A smaller grow is refused with `Error::SealGrowth(least)`, which the file service answers as BadRequest. The largest is what the device holds, less the new tree (`grow_most`).

## What changed

**taajfs:**
- **seal.rs:**
  - `grow_least`, `grow_most`, `device_end_at(total)`, and `grow_to(total)`. `grow_to` refuses a grow below the least, past u32, or past the device. On a device that cannot say its size, it reads the new tree's last block before anything is written.
  - `write_moved_tree` reads only the leaves the old tree had.
  - `BlockDevice::blocks` for a sealed device gives the most it may grow to, so growfs without a number grows as far as the disk holds. `shrinking` is renamed `resizing`.
- **device.rs** has two new trait methods, `grows_from` and `grow_own`, and **cache.rs** forwards them.
- **volume.rs:** an encrypted resize up asks the device (`grows_from`), then commits under the old end's ceiling. Per-user keys don't stop a grow: no file's blocks move.

**tfstool:** `grow` on an encrypted image works with `--key-file`. The image is first made as long as the new volume and its seal tree, and goes back to its old length if the grow is refused.

**growfs:** it now has `uses mnt`, so it reaches a volume mnt has mounted, as shrinkfs does. A grow by too little is explained in words.

## Left

Nothing of J118. J118 is Done.

## Testing note

- **taajfs host tests:** 354 unit tests pass, and so do sealed (23), slots (15) and user_keys (8). The new tests:
  - a grow whose tree is written past the old one: read back whole, scrubbed with nothing mended, checked clean;
  - a power cut at every write of a grow, both at the least size and at a bigger one. 28 writes each; every cut left the old size or the new, and no block key was used twice;
  - a grow past a node of the seal tree, so the tree gains a level;
  - a grow with no room on a device that cannot say its size: refused, nothing written;
  - copies, one seal copy, a disk with user slots (its slot block moves past the new tree), and per-user keys.
- **Mutations:** 5 of 6 were caught. The one missed is removing the ceiling during the grow's commit. No test makes an allocation past the old end inside that commit, so the ceiling stays as a guard that no test covers.
- **Coverage:** TaajFS 95.9% (floor 95).
- **tfstool** (7 and 11) and **the file service** (203) pass. tfstool's encrypted test shrinks the volume, grows it back to 3000 blocks, and checks the image length against `device_end`.
- **On TheTaaJ:** shrink64-test and aarch64-shrink-test pass. The encrypted boot now shrinks the volume 7932 -> 4096, is refused a grow to 4106, then runs `growfs /mnt`, which takes it back to 7932. High reads whole, a file written after the grow reads back, fsck is clean on the host, and nothing is on the disk in the clear. fstools64-test (a plain growfs) passes too.
