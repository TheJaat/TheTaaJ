# TaajFS version 7: the free map on the disk, and hashed directories

*Journal entry #NNN · J73 and J72, the `taajfs` lane (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by night, with quick checks only. The items: "the free map kept on the disk, written with each commit, so mount doesn't walk the whole tree" and "directories that aren't scanned: a name found by its hash". Built on J71 (group commits): the branch is stacked on it.*

## Why

Entry 190 measured what to bring down:
- **Mounting read about 2,100 blocks**, 8 MiB of a 32 MiB volume, half full or full. There was no free map on the disk: mounting walked the whole tree to learn which blocks were in use.
- **A name made in a directory of 2000 wrote 13 blocks, a rename 22, and a lookup walked the directory** (0.8 ms under KVM, nothing read: the cache held it). A directory was one chain of blocks, read from its start to find a name, and written again whole for every change.

## What it is

Version 7 of the format, `format::VERSION_FREE_MAP`. TheTaaJ's file service asks for it when it mounts a disk, as it asks for times (version 6). The host's tfstool never raises it, so what it writes stays what the C tool writes, and `crosscheck.sh` compares the same as before.

### The free map on the disk (J73)

- **One index block, and chunks after it when the volume is big.** The index holds its magic ("JAFM"), the number of chunks, the newest time any inode holds, 32 chunk numbers, and the in-use bits of the first 31,616 blocks: a whole volume of up to about 123 MiB. Each chunk after it covers 32,768 more blocks; 32 reach TaajFS's largest volume. The superblock's first reserved word says where the index is.
- **Copy-on-write, like everything else.** Each commit works out the map as it will be once the commit lands, before writing the superblock that points to it:
  - what only the old tree reached, and what was handed out since the last commit and is not in the new tree, is free;
  - what only the new tree reaches is used;
  - then the map's own blocks: a new index, always, and new blocks for the chunks that changed; the blocks they replace are free.
  A new block for one chunk can change another chunk, so this repeats until nothing more changes. Each new block is one that is free now and stays used, so nothing committed is written over. The unchanged chunks are shared with the map before.
- **The newest time is kept in the index.** Mounting learnt it from the walk. Without it, a clock behind the volume could give a new file a time older than an old one.
- **Mounting reads the map.** It is believed only if it holds together: the right magic and number of chunks, every chunk inside the volume, nothing past the end marked, and the superblocks and its own blocks marked. Otherwise mounting walks the tree, as before. A map that was not believed keeps its blocks out of use until the next commit writes a new one: the committed superblock still points to them, and file data there could one day read as a map.

A first version gave the map an index and a separate chunk even on a small volume, so a commit wrote two blocks more than before, and a small file cost 10% to 60% more time in fsbench. Putting the first bits in the index itself made it one.

### Hashed directories (J72)

- **Past four blocks (about 400 names), a directory on a version-7 volume is hashed:** its first block is an index ("JAFH") of buckets, each an ordinary chain of directory blocks. A name is in bucket `FNV-1a(name) % buckets`.
- **As many buckets as the names need:** 16 to start with, doubled whenever a bucket would need a second block (every name moved once), up to 512. So a bucket is a quarter to a half full, and the directory about twice the blocks a chain would take. The first version had a fixed 256: a directory of 2000 names was 257 blocks, mostly empty, more than the 1 MiB cache holds, and listing it, a page at a time, each page reading the whole directory, took 992 ms instead of 11. Sized to its names it is about 40 blocks, and listing takes 25 ms.
- **A lookup reads the index and one bucket**, and a change writes a new copy of that bucket and of the index, not of the whole directory.
- Everything that walks directories, such as the free map's rebuild, listing and `dump`, sees a hashed directory as its index followed by its buckets' chains.
- **Bucket by bucket at the commit, too.** The commit compares the old tree with the new to free what only the old one reached. For two hashed directories with the same number of buckets it reads only the buckets whose first blocks differ: a bucket both point to is the same blocks. The first version read both directories whole at every commit: blocks read per new name went from 0 to 326. Bucket by bucket it is 0.0.

## The numbers

**Exact, on the host** (fileserver's `blocks` example, the store `fs` uses):

| Request | Blocks written before → after | Flushes | Blocks read before → after |
|---|---|---|---|
| A new file of 1 KiB (TRUNCATE, then WRITE) | 10.0 → 12.0 | 4.0 | 0.0 → 0.0 |
| A file of 1 KiB removed | 3.5 → 4.5 | 2.0 | 1.0 → 1.0 |
| An empty file made in a directory, up to 2000 names | 13.3 → **6.1** | 2.0 | 0.0 → 0.0 |
| A name looked up in that directory of 2000 | 0 | 0 | 0.0 → 0.0 |
| A file renamed in it | 22.0 → **5.0** | 2.0 | 1.0 → 1.0 |
| Mounting a volume half full | | | 2,083 → **3** |
| Mounting it full | | | 2,098 → **3** |

A commit writes one block more (the map's index); a change in a big directory writes far fewer; mounting reads three blocks.

**Timed, on TheTaaJ** (`fsbench64-test`):

Before (J71's run) and after, on the PC under KVM with one CPU, and AArch64 emulated with one:

| Measurement | PC: before → after | AArch64: before → after |
|---|---|---|
| A name made in a directory of 2000 (us) | 2326.3 → **977.6** | 11179.9 → **3889.8** |
| A name looked up in it (us) | 716.0 → **165.6** | 4029.8 → **799.2** |
| A name removed from it (us) | 2154.7 → **917.8** | 10258.7 → **3262.0** |
| The 2000 listed (ms) | 11 → 25 | 62 → 121 |
| Mounting a full volume (ms) | 16.2 → **2.1** | 26.2 → **8.5** |
| A small file made, read, removed (us) | 1240.3, 255.2, 586.0 → 1375.9, 240.1, 694.4 | 6963.0, 1832.0, 3690.5 → 8045.7, 1731.5, 4033.2 |

- **Big directories: lookups 4 to 5 times faster, changes twice as fast.**
- **Mounting a full volume: 8 times faster under KVM**, 3 times emulated (where the CPU, not the disk, is most of it).
- **Listing a big directory takes twice as long**: its buckets are half empty, so it is twice the blocks.
- **A small file costs 10 to 18% more to make and remove**: the map's index is one more block written by every commit. The times vary that much between runs of the same code too (the group-commits entry, J71: 1240 and 1380 us for the same case), but the extra block is real. With group commits it is shared.

The full tables (both CPUs) are `build/fsbench64.log.summary`.

## Not done

- **J74 (checksums) and J75 (64-bit sizes and block numbers)**, the rest of what the lane's table calls version 7. Both change the shape of every pointer on the disk: a checksum where each block is pointed to from, and room for 64-bit numbers. A directory slot has no room for either, and volumes are raised in place, so old blocks stay as they are until written again. That is a format of its own, version 8, on a branch after this one. Version 7 is complete without it, and each version of TaajFS so far has been one step like this.
- **A hashed directory never becomes a chain again**, whatever it shrinks to: an empty one is an index with no buckets. Still correct, and one block bigger than it needs to be.
- **The map's chunks are not checksummed**: a map that holds together but is wrong would be believed. That is J74's: every block checked where it is pointed to from.

## In other lanes' files

- `fileserver/src/disk.rs` (the `files` lane's): `DiskStore::mount` asks for version 7.
- `tools/tfstool-rs/src/dump.rs`: the map (counted as in use) and hashed directories, in its tree.

## Checked

- **`cargo test` in taajfs**, 95 tests, 12 new. The test build compares the map with a walk of the tree at every commit and at every mount. Its mount does too: every mounted map is checked.
  - **the map:** kept and mounted from; passed over when damaged, then written whole again; 400 random changes with remounts; the power cut at every write; held changes (J71) writing one map; the newest time across a remount; a volume past the index's bits, whose chunk after it moves when it changes;
  - **hashed directories:** a directory of 600 names hashed on version 7, kept across a remount, emptied and removed; a chain below version 7; long names, a directory inside, renames between two hashed directories; a new name in one of 2000 writing at most 8 blocks; the power cut at every write of the change that hashes a directory.
- **`cargo test` in fileserver and tfstool-rs**, and `make tfscheck` (`crosscheck passed`: below version 7 nothing changed).
- **Boot tests:** `boot64-test`, `aarch64-keys-test`, `handles64-test`, `stick64-test` (the stick's volume raised to version 7 at its first mount), `fsbench64-test`, `make kernel64-test`: pass.
- The full `make test64` is for the night.

## Testing note

| Do | You should see |
|---|---|
| `cd fileserver && cargo run --release --example blocks` | `Mounting ... 3` blocks read; a new name in a directory of 2000: about 6 blocks written |
| `make boot64-test`, then `tfstool dump build/serial64.log.disk` | `format version 7`, `free map: index at block N, 0 chunks` |
| `make fsbench64-test` | the mount of a full volume in about 2 ms under KVM |

Automated: `cargo test` in taajfs and fileserver (in `make kernel64-test`), `make tfscheck`; the boot tests and `fsbench64-test` (part of `make test64`).
