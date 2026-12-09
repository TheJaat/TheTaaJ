# exFAT, read only (exfat-1)

*Journal entry #NNN · exfat-1, written on TheJat-WSL, 2026-12-09, in the night the user asked for every item of the day to get its next step. J119's first step, in the `files` lane; stacked on lanes-1.*

## Why

J119 asks for other systems' disks, exFAT first: most USB sticks and SD cards are sold formatted with it, and every card over 32 GiB is (SDXC requires it). TheTaaJ reads FAT (entry 248) and serves it at `/mnt` (entry 320), so a stick made on a camera or a phone today mounts only if it is small and old. A reader comes first, tested on the host, then the service.

## What it is

A module `exfat` in the `fat` crate (`fat/src/exfat/`), on the crate's `Sectors` trait. Like the rest of the crate it is `core` and `alloc` only, so the same code can serve TheTaaJ.

- **`ExFat::mount`** reads the boot region and checks it:
  - the jump, the name, the 53 zero bytes that tell exFAT from FAT, and the signature;
  - the sector size (512 B to 4 KiB) and the cluster size (up to 32 MiB);
  - one table or two;
  - the revision;
  - the table, heap and cluster count, which must fit each other, the volume and the device;
  - the root's cluster;
  - the twelfth sector's checksum over the eleven before it.

  A main region that fails is read from its backup. The backup's place depends on the sector size, so each size is tried, and the backup must say the size that put it there. From the root, the mount takes the allocation bitmap (the live one of two when the second table is live), the up-case table (its checksum checked, then expanded) and the label.
- **`list`, `find`, `read`, `read_entry`**, plus `label`, `serial`, `dirty`, `cluster_bytes`, `clusters` and `free_clusters`.
  - Names are found without case, through the volume's own up-case table. The name hash is compared first.
  - Each entry set is checked when it is read: its checksum; the stream entry after the file entry; the name entries after the stream; the name against its hash; the lengths (the written length within the length, a directory a whole number of clusters up to 256 MiB); its clusters inside the volume (a contiguous run all the way to its end).
  - A benign entry the reader does not know is passed over, as the specification says. A critical one is refused, since it could change how the file must be read. Deleted sets are passed over.
- **Reading** follows a chain, or a contiguous run (`NoFatChain`, whose table entries mean nothing).
  - The last place found in a chain is kept, so a file read from start to end follows its chain once.
  - Past the written length (`ValidDataLength`) a file reads as zeros.
  - Every cluster read must be one the bitmap says is used.
  - A chain that ends early, leaves the volume, meets a bad cluster or (the root's) loops is an error that says which.
- **Damage is always an error that says what**, never a panic. A test changes bytes of a volume at random 3,000 times, mounting and walking each one.
- **`fattool IMAGE exfat tree|label|free|cat PATH`**, and **`tools/exfat-check.sh`**, run by `make fatcheck`:
  - the volumes the tests make must be whole to exfatprogs' `fsck.exfat`;
  - the reader must mount six volumes `mkfs.exfat` makes: 512 B and 4 KiB sectors, clusters from 512 B to 1 MiB, and one of 2 GiB whose bitmap spans many clusters. It must find their label, an empty root, and the free clusters `dump.exfat` counts.
- **`fat` joins `tools/coverage.py`**, with a floor of 93.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where | A module of the `fat` crate, on its `Sectors` | A crate of its own: it would copy the device trait, the error type and FAT's date arithmetic, which exFAT shares |
| What the tests read | Volumes made by a builder in the tests that shares no code with the reader (its own checksums, hash, up-case table, layout), with each builder volume checked by `fsck.exfat` | Volumes the reader's own code writes: a reader and a writer by one author agree on the same mistake. And no exFAT writer runs on the host without root (no mtools for exFAT, mounting needs privileges), so a populated volume from Linux's own tools cannot be made here |
| Real volumes | `mkfs.exfat`'s, read in `exfat-check.sh` | None: the builder writes the up-case table one way, and real tables are written another (Bug 2 was found this way) |
| The backup boot region | Read when the main one fails | The main one only: one bad sector would lose a whole stick that keeps a copy for exactly this |
| Unknown entries | Benign ones passed over, critical ones refused | Both passed over: a critical one may change how a file must be read, and reading it wrong gives wrong bytes |
| Characters exFAT forbids in names (`: * ? " < > \ |`) | Read as they are; only NUL and `/` refused, since they would break a path | Refused: a stick written by a careless tool would become unreadable for a name |
| The bitmap | Every cluster read is checked against it | Not checked: a file whose cluster is marked free may share it with a later file; reading it as the file's could give another file's data |
| Writing | Not in this step | Written with the reader: the reader, its damage checks and its tests first; a writer must also keep the bitmap, the table, the set checksums and the up-case comparisons in step through power cuts |

## Bugs

1. **Found in review before the first run: the backup boot region was looked for at device sector 12.** That is right only for 512-byte sectors; with 4 KiB sectors the backup is at byte 49,152. Fix: each sector size is tried, and the backup must say that size. Proof: `a_damaged_boot_region_is_read_from_its_backup`.
2. **Found in review before the first run: the mount read the root with the bitmap check on, before it knew where the bitmap was.** With the bitmap still empty, every cluster read as free, and every mount would have failed. Fix: the check starts once the bitmap is known. Proof: every test mounts.
3. **Every volume `mkfs.exfat` makes was refused: "the up-case table ends in the middle of a run".** Evidence: `exfat-check.sh`'s first run. Cause: mkfs.exfat (and Windows) write the table's last unit, U+FFFF's own mapping, as the literal 0xFFFF. My reader took it for the start of a run with no count. Fix: a 0xFFFF at position 0xFFFF is the mapping. Proof: a unit test of such a table, and the six mkfs.exfat volumes mount.
4. **In the tests: the builder's checksums overflowed** (the specification's sums wrap at 16 and 32 bits). They now wrap.
5. **In the tests: two damage cases did not damage.**
   - Changing `c` to `C` in a name kept its hash, because the hash is of the name in capitals.
   - A flipped byte was past my 128-byte up-case table.

   The first run showed both: `Ok(())` where an error was wanted.
6. **In the tests: a test name held `:`, which exFAT forbids.** `fsck.exfat` said so. The name changed, and the reader keeps reading such names (the decision above).
7. **Not a bug: `fsck.exfat` refuses volumes with two tables** ("unsupported FAT count: 2"), because exfatprogs has no TexFAT. Those volumes are tested by the reader alone, and not written as samples.

## How I checked it

- `cd fat && cargo test`: 30 tests, 14 of them new:
  - a tree of every layout: contiguous, chained, fragmented, empty, half written, a 74-unit name with a surrogate pair, three directories deep, an empty directory;
  - reads at every kind of offset;
  - names without case, through the volume's table (`ÀBC` finds `àbc`);
  - free clusters, with a bitmap's spare bits set;
  - 4 KiB sectors, clusters to 32 KiB, a second live table;
  - a root of several clusters and a directory of 300 names;
  - every damage the reader names, each by its message (about 40 cases, with the foreign volumes);
  - benign and deleted entries;
  - 3,000 random damages with no panic;
  - the checksums, hash, up-case expansion and timestamps against the builder's.
- `make fatcheck`: `fat-check: 40 checks, mtools and fsck.fat agree`, then `exfat-check: 67 checks, fsck.exfat and dump.exfat agree (49 volumes of the tests', 6 of mkfs.exfat's)`.
- `python3 tools/coverage.py fat`: 94.0% of lines, 97.0% of functions. Over `exfat/mod.rs` alone: 99.6% of lines; the one line left is a device error.
- Nothing that boots changed.

## Not done

- **Serving it at `/mnt` (exfat-2).** This needs:
  - an `ExFatStore` beside `FatStore` in `fileserver`, read only;
  - `taajfs::partition::find_fat` accepting exFAT partitions (MBR type 0x07, GPT's basic data type, and a boot sector that says `EXFAT`);
  - `mnt` choosing the store by the boot sector;
  - a step in `mnt-test.sh` with a volume this builder makes (exfatprogs cannot fill one without root).
- **Writing** (a later step).
- **ext4 and NTFS, read only**: J119's next items.
- **exfatprogs is not installed on the build machines.** `exfat-check.sh` says so and checks nothing, as `fat-check.sh` does without mtools. I ran it with exfatprogs 1.3.2 unpacked from Ubuntu's package (`apt-get download exfatprogs`, `dpkg -x`). To run it everywhere: `sudo apt install exfatprogs`.

## What I learned

- A volume that `mkfs.exfat` made, with nothing in it, still found a bug that 30 tests against my own builder could not find: the builder and the reader had the same idea of how an up-case table ends. The specification allows both forms, and real tools write the other one.

## Testing note

- `cd fat && cargo test`: "30 passed".
- `make fatcheck` (with exfatprogs installed): ends with `exfat-check: 67 checks, fsck.exfat and dump.exfat agree (49 volumes of the tests', 6 of mkfs.exfat's)`; without it, `exfat-check: mkfs.exfat is not installed (sudo apt install exfatprogs): not checked`.
- `python3 tools/coverage.py fat`: `fat 94.0% ... 93`, at its floor.
