# NTFS, read only (ntfs-1)

*Journal entry #NNN · ntfs-1, written on TheJat-WSL, 2026-12-10. J119's last system, in the `files` lane; stacked on ext4-1 (whose entry, and the exfat ones, come with it until they are merged), so that `mnt`'s choice of reader is there already.*

## Why

J119 asks for other systems' disks: FAT, exFAT and ext4 were read; NTFS is Windows' own, and that of most external disks and many sticks that come from it. It waited for a test that is not only the reader against itself: mkntfs and ntfs-3g were on the machine all along, in `/usr/sbin`, which the shell's PATH did not have.

## What it is

**The system's tools, found** (its own commit, first):

- The Makefile now appends `/usr/sbin` and `/sbin` to PATH for every recipe, after whatever PATH has.
- `mnt-exfat-test.sh` does the same.
- So `mkfs.fat`, `fsck.exfat`, `mkntfs`, `e2fsck` and `sfdisk` are found from a PATH without them, and `make fatcheck` and the mnt tests no longer say "not checked" there.

**A new crate, `ntfs`** (`core` and `alloc` only, `#![forbid(unsafe_code)]`), on a byte-addressed `Device` as `ext4`'s:

- **The boot sector**, checked before anything is believed:
  - its name and signature;
  - the sector size (256 B to 4 KiB) and the cluster size (to 2 MiB);
  - record and index block sizes (512 B to 64 KiB);
  - that the volume fits its device, and that $MFT lies in it.
- **Records** (`record.rs`):
  - each is checked by its update sequence: each 512 bytes' last two must be the sequence number, and are given back what was saved. A record that fails is `Torn`, with its byte on the volume;
  - its in-use flag, where its attributes are, each attribute's length and name within it;
  - attributes are resident (the value in the record) or non-resident (a run list and sizes);
  - **attribute lists**: the records they name are read, each checked to belong to its file, and their attributes taken.
- **A directory entry's reference** must carry the record's sequence number, or the record was used again since the entry was written.
- **Bytes** (`data.rs`):
  - **run lists**, each run checked to lie in the volume;
  - **sparse runs** and bytes past the initialized size read as zeros;
  - extents from several records are joined, and must follow each other;
  - **compressed** streams in units of 16 clusters (4 KiB at most): all 16 stored, none (zeros), or LZNT1 chunks (`lznt1.rs`), where every reference is checked to lie in what was made and every length in its room.
- **Directories** (`index.rs`): the B+ tree of `$INDEX_ROOT` and the `INDX` blocks of `$INDEX_ALLOCATION`.
  - Each block is checked: its update sequence, its own VCN, its entries within it.
  - The block size must be the boot sector's. A VCN counts clusters, or 512 bytes when a cluster is bigger than a block.
  - A listing walks the tree in order, never reaching a block twice, at most 32 deep.
  - A lookup goes down it one node a level, comparing names through the volume's `$UpCase`: the name as written, else one in other letters, as Windows finds names.
  - DOS 8.3 names are hidden, and so are the system's records (below 16).
- **$STANDARD_INFORMATION**: times to 100 ns (as nanoseconds since 1970), Windows' attributes, compressed, sparse, encrypted. A file's links are its names that are not DOS names.
- **Links**:
  - Windows' symbolic links (reparse tag 0xA000000C) marked relative, their `\` turned to `/`;
  - ntfs-3g's own Interix links (a system file of `IntxLNK\1` and a UTF-16 target), when relative;
  - are shown as links. Junctions, absolute links and any other reparse point are listed (`Kind::Reparse`), and opening one is `Unsupported`.
- **Refused**:
  - **a hibernated Windows**: `hiberfil.sys` in the root beginning `hibr` or `HIBR`, which is what fast startup leaves too;
  - **a log with changes not made**: `$LogFile`'s restart page (with its update sequence) has a client in use and no clean flag.

  An emptied log (all 0xFF, as mkntfs and ntfs-3g leave it) is clean. A volume only marked dirty (`$Volume`'s flag: chkdsk wanted) is read, and says so (`dirty()`).
- **Encrypted files** are listed; opening one is `Unsupported("an encrypted file")`.
- **NTFS versions** other than 3.x are refused.
- **`$Bitmap`** gives the free clusters, counted 4 KiB at a time.
- **`examples/ntfstool.rs`**: `tree`, `cat`, `stat`, `label`, `free`.

**Tests** (`make ntfscheck`):

- `src/tests.rs`: run lists with signed places, outside the volume, empty runs; update sequences, whole and torn; LZNT1 literals and an overlapping reference, references before the start and past the room, a reference cut in half; times; errors.
- `tests/volumes.rs` makes volumes with `mkntfs` and fills them through `ntfs-3g` (FUSE, no root), with ntfs-3g's own attributes and reparse data written through it (from Python's `os.setxattr`; no `setfattr` is installed):
  - small, big, empty and sparse files, a name past ASCII, a tree 21 deep, 3000 names in one directory (an index of three levels: ntfs-3g gives 3000 such names 187 index blocks, 11 of them inner ones that lead to others - counted from the raw blocks, not by the crate);
  - a hard link;
  - ntfs-3g links relative and absolute; Windows symbolic links relative and absolute; a junction;
  - 60 named streams on one file, so its attributes need an attribute list (checked with `ntfsinfo`);
  - compressed files: text, noise, a tiny one, a sparse one (checked COMPRESSED with `ntfsinfo`);
  - a time to 100 ns.

  This runs with clusters of 4 KiB, 512 bytes and 64 KiB (no compression at 64 KiB: NTFS has none). Each volume is compared with what was put there: every name, kind, byte and target. Lookups of every seventh of the 3000 and in other letters, links counts, time, compressed and sparse flags, refusals, free clusters.
- **Refused or said**, on small volumes:
  - `hiberfil.sys` beginning `hibr` (refused) or `wake` (read);
  - a restart page in `$LogFile` (written with its update sequence, at the place `ntfsinfo -v` gives) in use (refused) or clean (read);
  - `$Volume`'s dirty flag set (read, `dirty()`);
  - a file's encrypted attribute set (listed, not read);
  - a record's second half's sequence number changed (`Torn`, at the record's byte).

  The records are changed by hand, their update sequences kept, not through the crate.
- **2000 randomly damaged copies** of a small volume (1 to 4 bits flipped, mostly in the boot sector and $MFT) give errors, never a panic.
- `tools/ntfs-check.sh` copies a tree onto volumes of the three cluster sizes with `cp -a --sparse=always` through ntfs-3g. It compares `ntfstool tree` with `find`, files with `cmp`, link counts, and free clusters with `ntfsinfo -m`.
- `ntfs` joins `tools/coverage.py`, floor 90.

**`NtfsStore`** (`fileserver/src/ntfs.rs`), read only like exfat-2's ExFatStore:

- Names are found as Windows finds them; links are followed by the file service (`find_link`), and reading one is `Link`.
- A link's size is its target's, as on every store.
- Other reparse points and encrypted files are listed as files, and opening one is `NotSupported`.
- No owners or modes: files r--, directories r-x. Link counts and times are the volume's.

**`mnt`** tells NTFS by the boot sector's name, on a whole disk or in a partition of type 0x07 (exFAT's too) or GPT's basic data:

- `[mnt] ready: install.disk's NTFS at sectors ... at /mnt, read only`;
- with a dirty volume, `... is marked dirty: Windows wants chkdsk run on it`;
- a hibernated or unclean one is not mounted, and the reason is said.

**`tools/mnt-ntfs-test.sh`**, in `mnt64-test` and `aarch64-mnt-test`:

- a volume made by mkntfs and filled through ntfs-3g, in an MBR partition of type 0x07;
- the shell reads `HELLO.TXT` (in other letters), counts a 3000-line file, finds a name among 2000 through the index, reads 4 levels down, follows a link, reads a hard link, and counts a compressed file;
- a write must be refused, and the disk be byte for byte as it was.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A hibernated or fast-started Windows | Refused | Read: Windows holds changes in memory it will write when it wakes; what the disk holds is not the volume, and anything that writes it later loses them |
| A log with changes not made | Refused | Replayed: that is writing, and a read-only mount must not write |
| Dirty only | Read, and said | Refused: chkdsk wanted is not changes missing; the log is clean |
| Links | Relative ones, followed by the file service | Absolute ones too: `C:\...` and `/...` name another system's root, which TheTaaJ's paths cannot reach; a junction is always absolute |
| Names | As written, else in other letters | Exact only: Windows' programs name files in any case, and NTFS keeps them ordered so |
| Modes | r-- and r-x | POSIX modes from ntfs-3g's mapping: it needs a user mapping file, and Windows keeps none |
| Compression | Units read whole and kept (one) | Chunk by chunk: a unit is 64 KiB at most, and a file read in order reads it once |
| Test volumes | Filled by ntfs-3g through FUSE | Built by hand: a reader tested against its own builder agrees with its own mistakes; ntfs-3g is what Linux writes NTFS with |

## Bugs

1. **Found in review before the first test: a junction was a directory.** A junction is a directory record with a reparse point. `stat` looked at the directory flag first, so a junction would have been listed, and walked, as a plain directory. Fix: the reparse point first. Proof: the junction in every volume test is `Kind::Reparse`, and opening it is `Unsupported`.
2. **Found by the store's test: a link's size was its Interix data's (26 bytes for `hello.txt`), not its target's (9).** Every other store says a link's size is its target's length. Fix: `NtfsStore` measures the target. Proof: `files_links_and_hard_links_are_read`.
3. **Two fields the crate read and never used became checks:**
   - the index block size of each directory must be the boot sector's;
   - a directory entry's sequence number must be its record's (a stale entry, to a record used again, is damage).

   Both were warnings in the first build.
4. **In the tests:**
   - `ntfsinfo -F` prints a run list only with `-v`;
   - there is no `setfattr` here (Python's `os.setxattr` writes ntfs-3g's attributes instead).
5. **None found in the crate by the volumes.** All three cluster sizes, the compressed units, the attribute list, the multi-level index and the links read back whole on the first run, and the fuzz test never panicked.

## How I checked it

- `cd ntfs && cargo test`: 4 unit tests, 3 volume tests (three cluster sizes; refusals; 2000 damaged copies).
- `make ntfscheck`: `ntfs-check: 6099 checks, ntfs-3g's volumes read back as the tree put on them (clusters of 4 KiB, 512 bytes and 64 KiB), free clusters as ntfsinfo counts them`.
- `python3 tools/coverage.py ntfs`: 90.9%, floor 90.
- `cd fileserver && cargo test`: 101 passed, 2 of them new.
- `make mnt64-test`: passed on its first run. After the FAT, exFAT and ext4 boots: `mnt-ntfs: read through a partition of type 0x07 - names in any case, an index of several levels, a link, a hard link, a compressed file - every change refused, the disk unchanged`. (It said "two levels" then; the index has three, so the words were mended, and nothing else.)
- `make aarch64-mnt-test`: passed, the same line on AArch64.
- `make boot64-test`, `make aarch64-test`: passed. touched-parts chose these, the two mnt tests, `ntfscheck` and `coverage` (ntfs 90.9%, fileserver 90.2%).
- `tools/lanes-check.py`: OK. `tools/ready-check.py` finds only the stacked journals: this entry, ext4-1's and the three exfat ones, and lanes-1's and spawn-1's from the base.

## Not done

- **Writing NTFS.**
- **Replaying `$LogFile`**: refused instead.
- **Absolute links and junctions** are listed, not followed.
- **Named streams** (alternate data streams) and extended attributes are not shown.
- **Encrypted files (EFS)** are listed, not read.
- **POSIX modes and owners** (ntfs-3g's user mapping) are not read.
- **Names longer than 64 bytes** cannot be opened: the file protocol's own limit (`COMPONENT_MAX`), as on the other systems.
- **The book's quotes that main has moved on from**: docs-quotes-1 mends them, separately.

## Testing note

- `cd ntfs && cargo test`: "4 passed" and "3 passed"; without ntfs-3g or FUSE the volume tests say so and pass.
- `make ntfscheck`: ends with `ntfs-check: 6099 checks, ntfs-3g's volumes read back as the tree put on them`.
- `make mnt64-test`: after the FAT, exFAT and ext4 boots, `mnt-ntfs: read through a partition of type 0x07 - names in any case, an index of several levels, a link, a hard link, a compressed file - every change refused, the disk unchanged`, then `mnt64-test passed`. `make aarch64-mnt-test`: the same on AArch64.
