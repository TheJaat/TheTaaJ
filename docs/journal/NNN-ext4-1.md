# ext4, read only (ext4-1)

*Journal entry #NNN · ext4-1, written on TheJat-WSL, 2026-12-10. J119's next system, in the `files` lane; stacked on exfat-3 (whose entry, and exfat-1's and exfat-2's, come with it until they are merged), so that `mnt`'s choice of reader is there already.*

## Why

J119 asks for other systems' disks. After exFAT, the most common one TheTaaJ meets is Linux's own: ext4, and ext2 and ext3 before it. Most of them are on disks and partitions Linux made, and on sticks people formatted on Linux. This step reads them, and serves them at `/mnt`.

## What it is

**A new crate, `ext4`** (`core` and `alloc` only, `#![forbid(unsafe_code)]`), on a small `Device` trait (bytes from an offset):

- **The superblock** at byte 1024 is checked before anything is believed:
  - the magic;
  - with metadata_csum, its CRC32C (the checksum type must be CRC32C);
  - the revision;
  - the block size (1 to 64 KiB);
  - that the volume fits its device, and that groups, blocks and inodes agree;
  - the inode size and the descriptor size;
  - the label and the hash seed.
- **Features.** Each incompatible feature is known by its name, and either read or refused:
  - **refused:** compression, journal_dev (an external journal, not a file system), dirdata, encrypt, casefold, and any bit no ext4 has;
  - **read:** filetype, extent, 64bit, flex_bg, meta_bg, mmp, metadata_csum_seed, large_dir, inline_data, and ea_inode (which only affects attributes, which are not read).
- **needs_recovery is refused**: "its journal needs recovery (it was not unmounted cleanly): Linux, or e2fsck, must replay it first". A volume not cleanly unmounted with nothing to replay is read, and says so (`clean()`).
- **Group descriptors**, 32 bytes or (64bit) larger, also under meta_bg. Each is checked against its CRC32C (metadata_csum) or CRC16 (gdt_csum/uninit_bg), and its inode table must lie in the volume.
- **Inodes**, each checked against its checksum, low and high halves:
  - an inode a directory names must have links, and its table must have been initialized;
  - owners and groups are 32-bit;
  - times carry nanoseconds and the two epoch bits past 2038; creation time is read where the inode keeps it.
- **A file's blocks** (`map.rs`):
  - an extent tree up to depth 5, each node checked: its magic, its room, its depth against its parent's, its checksum;
  - unwritten extents and holes read as zeros;
  - ext2's twelve direct blocks and single, double and triple indirect ones;
  - inline data: the 60 bytes of `i_block` and the in-inode `system.data` attribute.
- **Directories** (`dir.rs`):
  - entries are checked to lie within their block, with lengths they can have;
  - each leaf block is checked against its tail's checksum;
  - inline directories are read, their parent from the first word.
- **Hashed directories** (htree):
  - the root's info is checked (zero field, length 8, depth below 2, or 3 with large_dir);
  - each index block's count, limit, order and checksum are checked;
  - a lookup goes down the index by the name's hash, half-MD4, TEA or the legacy one, signed or unsigned, with the volume's seed, as Linux's `ext4fs_dirhash`. It goes on into the next leaf while hashes collide across leaves.
  - A listing reads every block; index blocks hold no entries, as Linux's design means.
- **Symbolic links**:
  - fast ones (the target in `i_block`, told by Linux's rule: no blocks but an attribute block's, no inline data);
  - slow ones (in blocks, or inline).
- **Every number from the disk is checked before it is used** as a place, a size or a count. Block numbers must lie in the volume, and a directory is at most 4 GiB. The only allocations are a block, an inode, or what the caller asked to read. A damaged volume gives an error that says what, never a panic.
- **`examples/ext4tool.rs`**: `tree`, `cat`, `stat`, `label`, `free`.

**Tests** (`make ext4check`):

- `src/tests.rs`: the checksums against their published check values (CRC-32C 0xE3069283, CRC-16/MODBUS 0x4B37); times; refusals of what is not ext4; the hashes' fixed points.
- `tests/volumes.rs` makes a tree here and puts it on volumes with Linux's own `mkfs.ext4 -d` (no root needed). The tree has:
  - small, big (700 KB), empty and sparse files;
  - names with spaces and past ASCII;
  - a tree 24 deep;
  - 5000 names in one directory;
  - fast and slow links;
  - modes of its own.

  `e2fsck -D` then gives big directories their index, and `e2fsck -n` finds each volume clean. There are seven shapes:
  1. ext4 as mkfs makes it (64bit, metadata_csum, 4 KiB);
  2. no metadata_csum or 64bit, with uninit_bg (1 KiB);
  3. inline_data;
  4. meta_bg with TEA's hash;
  5. the legacy hash (2 KiB blocks);
  6. ext3;
  7. ext2 with 128-byte inodes.

  Each is compared with the tree in full: names, kinds, every byte, link targets, modes, owners, groups, times. 716 of the 5000 names are looked up through the index, which must be hashed by the hash the volume was made with.
- **Damage**:
  - each feature to refuse is refused by name, and needs_recovery as such;
  - a byte flipped in each block of a small volume makes whatever reads it fail with that checksum's error and that block (inode, directory block, hash index, extent node and group descriptor were all hit);
  - 4,500 randomly damaged copies of three volumes (checksummed, not, ext2; 1 to 4 bits flipped each) give errors, never a panic.
- `tools/ext4-check.sh` does the same from the shell with `ext4tool`: seven shapes of a tree with 3000 names, the tree as `find` sees it against `ext4tool tree`, files compared with `cmp`.
- `ext4` joins `tools/coverage.py`, floor 87.

**`Ext4Store`** (`fileserver/src/ext4.rs`), read only like exfat-2's ExFatStore:

- Every change is refused as ReadOnly, or what another store would say first.
- Modes, owners, groups, link counts and nanosecond times come from the inode. The stamp is the time changed, to 2^-16 s.
- Links: `read_link`, and `find_link` for the file service to follow them itself (J77). Reading a link as a file is `Link`.
- Devices, pipes and sockets are listed as empty files.

**`taajfs::partition::find_linux`**: MBR type 0x83, or GPT's Linux filesystem type (0FC63DAF-8483-4772-8E79-3D69D8477DE4).

**`mnt`**:

- It takes a disk that is ext4 throughout (magic at byte 1024), or a Linux partition when there is no FAT one.
- It tells ext4 by the superblock's magic and mounts it read only (on a read-only disk too).
- It says `[mnt] ready: install.disk's ext4 at sectors ... at /mnt, read only`, and whether the volume was unclean or has errors Linux found.

**`tools/mnt-ext4-test.sh`**, in `mnt64-test` and `aarch64-mnt-test`:

- The volume is made by mkfs.ext4 and indexed by e2fsck -D, in an MBR partition of type 0x83.
- The shell lists it, reads a file, counts a 3000-line one, finds a name among 3000 through the hash index, reads 4 levels down, and follows a fast link and a slow one.
- A write must be refused, and the disk be byte for byte as it was.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where | A crate of its own, on a byte-addressed `Device` | Inside `fat`: ext4 shares nothing with FAT but being a disk; mnt adapts its sectors (12 lines) |
| needs_recovery | Refused, saying why | Read anyway: the blocks hold what was there before the last changes, which the journal holds; replaying it is writing, and a read-only mount must not write |
| Unclean, nothing to replay | Read, and said | Refused: ext2's volumes have no journal, and are unclean after any pull of the plug; what they hold is what was written |
| Unknown ro_compat features | Read | Refused: ro_compat means "safe to read", by ext4's own rule |
| A lookup in a hashed directory | Down the index by the name's hash, as Linux | A linear scan of every block (which also works): the index is the feature, and the tests then check the hashes against Linux's own volumes - a wrong hash would miss names |
| Checksums | Every one there is, failing with its block | Only the superblock's: a damaged inode read as a good one gives wrong bytes |
| Names not UTF-8 | Listed lossy (U+FFFD); not openable by that name | Refused: one odd name would hide a whole directory |
| Links | Followed by the file service (`find_link`) | Followed by the store: the service already follows its own disk's, with its loop limit |
| Devices, pipes, sockets | Empty files in a listing | Hidden: a listing should show what is there |

## Bugs

1. **Found in review before the boot: reading a symbolic link through `Ext4Store` gave its target as the file's bytes.** The file service expects `Link` from a store, and then follows the link itself, as PackageStore does. `cat /mnt/link` would have printed `hello.txt` instead of hello.txt's contents. Fix: `read` of a link is `Link`. Proof: `files_links_and_what_posix_keeps_are_read`, and the boot's `cat /mnt/link`.
2. **Not ours: mke2fs 1.47.2, with inline_data, writes a sparse file short.** A 2,000,000-byte file with data at 1,000,000 is 1,000,448 bytes on the volume; debugfs says the same size. The reader reads what is there; the tests check those bytes are the file's start, and say why.
3. **Not ours: `mkfs.ext4 -d` keeps times to the second only.** The nanosecond reading is tested on one file whose `mtime_extra` debugfs sets (123456789, past the epoch bits).
4. **In the boot test: the slow link's target went through a 70-byte name, past the file protocol's 64 (`COMPONENT_MAX`).** `cat /mnt/longlink` said "not a valid name". `ls` had listed the link and its target, so the reader was right; the test's name was not one TheTaaJ's paths can hold. Fix: a 63-byte target made of three shorter names (still too long for the inode, so still a slow link). The limit itself is in Not done.
5. **In the tests:**
   - the first images were too small for 5000 files of a block each, at 4 KiB;
   - mkfs.ext4 has no `hash_alg` (tune2fs has, before e2fsck -D);
   - `lost+found` was not in the source tree;
   - a damaged group descriptor fails the mount itself, which the checksum test had skipped as "not mounted".

   Each was found by the first runs and mended.
6. **None found in the crate by the volumes.** Every shape read back whole, and every looked-up name was found through its index (half-MD4, TEA and legacy), on the first run that could make the volumes.

## How I checked it

- `cd ext4 && cargo test`: 4 unit tests, 4 volume tests (7 shapes, damage, 4,500 damaged copies).
- `make ext4check`: `ext4-check: 21230 checks, mkfs.ext4's volumes read back as the tree they were made from (7 kinds: ...)`.
- `python3 tools/coverage.py ext4`: 87.9% of lines, floor 87.
- `cd fileserver && cargo test`: 99 passed, 3 of them new (Ext4Store).
- `cd taajfs && cargo test partition`: 15 passed, 1 new (find_linux).
- `make mnt64-test`: passed (on its second run: Bug 4). After the FAT and exFAT boots, `mnt-ext4: read through a Linux partition - a hashed directory, a deep tree, fast and slow links - every change refused, the disk unchanged`.
- `make aarch64-mnt-test`: passed, the same line on AArch64.
- `make boot64-test`, `make aarch64-test`: passed. touched-parts chose these, the two mnt tests, `ext4check` and `coverage` (fileserver 90.6%, taajfs 95.2%, ext4 87.9%).
- `tools/lanes-check.py`: OK. `tools/ready-check.py`: the Cargo.lock files of `fuzz` and `libc`, which reach the file service, needed `ext4` added (committed). Now it finds only the stacked journals: this entry, the three exfat ones, and lanes-1's and spawn-1's from the base.

## Not done

- **Replaying a journal** (needs_recovery): refused instead. Linux or `e2fsck` mends it.
- **Writing ext4.**
- **Extended attributes and ACLs** are not read (and not shown).
- **Encrypted directories** (encrypt), **case-folded ones** (casefold) and **dirdata** are refused whole.
- **Names that are not UTF-8** are listed but cannot be opened.
- **Names longer than 64 bytes** (ext4 allows 255) are listed but cannot be opened: the file protocol's own limit on one name (`COMPONENT_MAX`), as for FAT's and exFAT's long names.
- **A volume on an external journal device** (journal_dev): the journal device is refused, and a volume using one reads only if it needs no recovery.
- **The book's `fileserver/src/lib.rs:49-60` quote** was already out of step before this branch; it is not this branch's to mend.
- **NTFS, read only**: J119's next item.

## Testing note

- `cd ext4 && cargo test`: "4 passed" twice (unit, volumes); without e2fsprogs the volume tests say so and pass.
- `make ext4check`: ends with `ext4-check: 21230 checks, mkfs.ext4's volumes read back as the tree they were made from`.
- `make mnt64-test`: after the FAT and exFAT boots, `mnt-ext4: read through a Linux partition - a hashed directory, a deep tree, fast and slow links - every change refused, the disk unchanged`, then `mnt64-test passed`. `make aarch64-mnt-test`: the same on AArch64.
