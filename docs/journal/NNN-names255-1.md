# Names of 255 bytes, a free map of two levels, and resizing (names255-1)

*Journal entry #NNN · names255-1, written on TheJat-WSL, 2026-12-09, the night the user asked for every item's next real step. J118, in the `taajfs` lane; stacked on copies-1. TaajFS version 17.*

## Why

J118 asks for three limits to be raised:
- **Names.** TaajFS allowed 64 bytes in a name (entry 094); Linux, the BSDs and POSIX's usual `NAME_MAX` allow 255. A file copied from another system with a long name could not be stored.
- **Volume size.** The free map's index named at most 256 chunks, so a volume of version 8 stopped at about 32 GiB (entry 230). Disks are bigger.
- **Resizing.** A volume could not be grown or shrunk, for example after its partition or image was made bigger.

## What it is

**Version 17** (`VERSION_LIMITS`, now `VERSION_NEWEST`).

- **Names up to 255 bytes** (`LONG_NAME_MAX`; the old limit is `OLD_LONG_NAME_MAX`, 64).
  - An entry of a version-8 directory block takes up to five 64-byte slots: 40 bytes of name in the first, then 60 in each `TYPE_MORE` slot after it (`DIR8_NAME_SLOTS`, `MORE_NAME8`).
  - Version 8 put 24 bytes in its one extra slot, NUL padded: those are the same bytes. So a name of up to 64 bytes is written exactly as before, and only a longer one raises the volume (`allow_name`).
  - A raise from below 8 goes straight to 17. Every directory block written from then on is in version 8's layout.
- **A free map of two levels** (`MAP_MAGIC9`, "JAM9").
  - A map of more chunks than an index names (256) has an index whose pointers each name a group block of 341 chunk pointers.
  - That reaches `MAX_BLOCKS17`, 2,860,523,392 blocks: about 10.6 TiB, under what a u32 block number reaches.
  - A commit writes a new group only when one of its chunks moved. A volume of 32 GiB or less keeps the one-level "JAM8".
- **A features word.** Version 16 meant "every metadata block has a copy". From 17 on, the superblock's spare second word is a features word, and copies are one bit of it (`FEATURE_COPIES`, `Superblock::copies`).
  - A volume of 16 raised to 17 keeps its copies, and says so.
  - A volume raised to 17 for a long name gets none, unless asked.
  - A superblock with a feature bit this code does not know is not valid.
- **`Volume::drop_copies`**: copies dropped (version 17), in one commit that frees them. `allow_copies` works on a volume of 17 too, and leaves it at 17.
- **`Volume::resize(total)`**, `tfstool grow IMAGE BLOCKS` and `tfstool shrink IMAGE BLOCKS`. One commit with the tree unchanged: only the superblock's count and the free map differ. A power cut leaves the old size or the new.
  - **Growing** first reads the device's new last block, so a device too small is an error before anything is written.
  - **Shrinking** requires every block at or past the new end to be free, except the map's own blocks, which the commit writes again below it. Otherwise it fails with `Error::InUse(n)` and changes nothing.
  - **Past a version's limit**, the volume is raised first: to 8 past 4 GiB, to 17 past 32 GiB.
  - **With copies**: `copy_of` places copies by the volume's size, so they are dropped, the volume resized, and the copies made again at their new places. If the new size has no room for them, the old size is given back, copies and all (`Error::Full`).
  - **tfstool** checks the volume first and refuses a damaged one: a block whose copy alone is good would be lost when the copies are dropped. It resizes only a whole image, not one in a partition. It sets the image's length: before growing, after shrinking.
- **The checker** reads the two-level map, and takes copies from the features word.
- **tfstool `dump`** describes version 17 and its features.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Long names | More 64-byte slots, 60 bytes of name in each | Bigger slots: every short name pays. A name stored in a block of its own: a read more for each long name |
| Names of 41-64 bytes | Written as version 8 wrote them | A new layout for every long name: the volume raised for names older code reads |
| Copies at version 17 | A bit of a features word | Version numbers alone: long names or a big volume would force copies (twice the metadata) on everyone |
| The bigger map | A second level, only past 256 chunks | Always two levels: a block more on every small volume. Bigger chunk pointers: a new index layout for all |
| Resizing with copies | Drop, resize, make again: each step its own commit, power-safe | Every copy moved in the one commit: the free map would need the old tree's copies at the old size and the new ones at the new size at once |
| Shrinking over used blocks | Refused, with how many | Moving them: every pointer to a moved block changes, up to the root. Its own step |
| A shrink with no room for copies | The old size given back | Leaving it smaller without copies: a volume silently less safe than it was |
| The file service's names | Unchanged at 64 (`COMPONENT_MAX`) | Raised here: the path's length travels in one byte (200 at most); a protocol change for libc and every client |

## Bugs

1. **A shrink too small for the copies left the volume without them.** Evidence: `tfstool shrink v.img 50` on a volume with copies printed "no free blocks", and the volume was 50 blocks with no copies. Cause: `resize` dropped the copies and shrank, then `allow_copies` failed as full, and nothing put them back. Fix: if the copies do not fit at the new size, the old size is given back and the copies are made again. Proof: `a_volume_too_small_for_its_copies_is_not_shrunk`.
2. **A kept chunk could lie past a shrunk volume's end.** Found while reviewing, before any test failed. A map of as many chunks as before keeps every chunk whose bits did not change, wherever its block is; a shrink past such a block would leave the map pointing outside the volume. Fix: the old map is kept only if all its blocks are inside the volume. Proof: `a_shrink_writes_again_a_chunk_of_the_map_left_past_the_new_end`. A test-only start for allocation (`low_mark`) puts the first chunk past the new end while its bits stay the same. Without the fix the shrink fails with "block 50102 is outside the volume"; with it the map is inside the volume, mounts from the disk, and checks clean.
3. **Copying a 255-byte name panicked in the old layouts.** Evidence: `DirEntry::parse` and `write_to` copied "the rest of the name" into a slot of 36 bytes. With a 255-byte array, the rest is 227 bytes, and the slice lengths did not match. Fix: both now copy only bytes 28 to 64. Proof: `a_long_name_takes_a_second_slot` and the version-5 tests.
4. **My tests' mistakes:**
   - Three old tests meant "the longest name of version 5" by `LONG_NAME_MAX`; they now say `OLD_LONG_NAME_MAX`.
   - Two tests took a snapshot named "s", which `with_copies` already has.
   - The free-block arithmetic of the grow tests forgot the map's new chunks.

## How I checked it

- `cargo test` in `taajfs`: 244 tests, 16 new:
  - 255-byte names: raising to 17 from version 8 and straight from version 1; directories, renames and symbolic links; a hashed directory of 80 names of 255 bytes, its names indexed, queried and renamed; a power cut at every write of the raise.
  - The layouts: five slots for 255 bytes; a 64-byte name's bytes the same as version 8's.
  - The features word: copies kept through the raise; copies dropped and made again on 17; an unknown feature refused.
  - Resizing: growing and shrinking; a shrink past a chunk of the map whose bits did not change; refusals (`InUse`, a device too small, `BadSize`); a volume with copies and a snapshot grown and shrunk, with every copy checked at its new place; a shrink too small for the copies refused; a power cut at every write of a grow and a shrink of a volume with copies.
  - The two-level map: a sparse volume grown from 8 GiB to 43 GiB, its map 345 chunks in two groups; a change moving only the first group; read back after remount; checked clean; shrunk back to one level.
  - The every-version check test, now with 16 and 17.
- `fileserver`: 92 tests. `make coverage`: taajfs 95.4% of lines (floor 95), fileserver 89.0% (floor 88).
- By hand: `tfstool put` of a 255-byte name, `copies`, `grow` 4096 to 10000 blocks (image 40,960,000 bytes), `shrink` to 5000 (20,480,000), `fsck` clean after each, and the file read back byte for byte.

## Not done

- **Names of 255 bytes do not reach programs on TheTaaJ yet.** The file service checks every name against `protocol::COMPONENT_MAX` (64) and every path against `protocol::NAME_MAX` (200, its length one byte of the request). libc's `NAME_MAX` and `pathconf(_PC_NAME_MAX)` say 64. So a long name made by tfstool is listed (a listing gives a name's length in a byte, and libc's `d_name` holds 255), but it cannot be opened, made or renamed through the service. The protocol change needed:
  - a request's path length in two bytes;
  - `COMPONENT_MAX` 255;
  - `NAME_MAX` as long as a message allows (at least 1024, POSIX's `PATH_MAX` minimum being 256);
  - libc's `NAME_MAX`, `PATH_MAX` and `pathconf` from them;
  - `pkg`'s own `COMPONENT_MAX`;
  - every client of the protocol (libc, `user::files`, the shell) rebuilt in the same branch, with a protocol version so an old client is refused cleanly.
- **Moving used blocks to shrink**, and **resizing on TheTaaJ** (a request in the file service, and the partition grown with it).
- **Memory for a huge volume:** the map is a bit per block in memory, twice (the bitmap, and each chunk's last written bits). A 10 TiB volume needs about 700 MiB to mount. The format allows it; keeping chunks only on the disk is a later step.
- **J118's row** is on `spawn-1`, not under this branch: its note waits for a later branch.

## What I learned

- A version number says what a volume *may* hold, and old code reads it so. A property every volume of that version *has*, as copies at 16, cannot be optional at a later version without a word that says so. The superblock's spare word was there for that.

## Testing note

- `cd taajfs && cargo test`: "244 passed".
- `tfstool grow v.img 10000`, then `tfstool fsck v.img`: "clean". `tfstool shrink v.img 5000`: "shrink: 10000 -> 5000 blocks". A shrink over used blocks: "N blocks at or past the new end are in use".
