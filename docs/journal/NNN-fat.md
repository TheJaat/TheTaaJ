# FAT: USB sticks made elsewhere, and the EFI partition

*Journal entry #NNN · J68, the `taajfs` lane (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by night, with quick checks only. The item: "FAT32, read and write, as its own service: USB sticks made elsewhere, and the EFI partition". This entry is the file system and its store. Starting it as a service, under `/mnt`, is J67's, which must change the shell's grants (`shell.rs`, the desktop lane's tonight). Stacked on K11 (GPT), which J67 needs.*

## Why

Every USB stick, SD card and camera card made elsewhere is FAT. So is every EFI system partition, including the one on TheTaaJ's own boot stick. A machine that cannot read them cannot take a file from another, or look at its own boot partition.

## What it is

### The `fat` crate

A new crate, `fat/`, with `core` and `alloc` only, as TaajFS. The same code serves the host and TheTaaJ's file service.

- **Kinds:** FAT12, FAT16 and FAT32. The kind is decided by the number of clusters, as Microsoft's specification says. Sectors may be of 512 to 4096 bytes. FAT32's FSInfo is kept, and so is a choice of which FAT copy is used.
- **Long names (VFAT)**, read and written in UTF-16:
  - a name that is already an 8.3 name in capitals is kept as only that;
  - any other gets a long name, and a short name made of it (`Read Me.txt` is `README~1.TXT`), numbered past the ones taken;
  - short names' bytes past ASCII are code page 437, as Linux reads them;
  - Windows NT's small-letter flags are read;
  - names are compared in any case, as FAT's are everywhere.
- **Every change:**
  - writing at any offset, the gap zeros;
  - files made longer and shorter;
  - directories made and removed;
  - renames, also of directories (their `..` follows them), not into themselves;
  - a directory grows as it fills; FAT12 and FAT16's fixed root says Full;
  - times in FAT's two-second steps, from a clock given.
- **`format`** makes a new volume of any kind, as mkfs.fat lays one out: clusters as small as the kind allows, two FATs, a label, and boot code that says the disk is not for booting.

FAT is not copy-on-write. Each change is written in the order that leaves the least wrong if the power goes: the data, then the table's links, then the directory entry that makes it seen. Removing goes the other way. A cut can leave clusters lost, which fsck.fat mends. It cannot leave a file with clusters that are free or another file's. A test cuts the power at each of 40 points in two writes and checks just that.

### `FatStore`

The fileserver's `Store` on a FAT volume: the file protocol every service speaks (J61), so anything that uses files can use these. What FAT lacks, it adds:
- **Stamps** (`make` compares them; they must only grow). A file not changed since the service started has its FAT time, shifted. A file changed has a stamp past every other given; renames take it along.
- **Rename over something:** POSIX's rename replaces what is there, as the other stores do. FAT cannot do it in one write, so what was there goes first. A cut between leaves the old name only.

## How it is held to what it should do

**`make fatcheck`**, new, a part of `make test64`. It runs the crate's 16 tests, then `tools/fat-check.sh`. The script uses the crate's `fattool` example on real images, against the FAT tools every Linux has: mtools, which reads and writes FAT, and fsck.fat, which says whether a volume is whole. For each of FAT12, FAT16 and FAT32:
1. **mkfs.fat makes a volume and mtools fills it:**
   - files of 0, 1, 511, 512, 513, 2049, 4096 and 70,000 bytes;
   - names in capitals, in small letters (kept as a short name and its flags), mixed, long with blanks and dots, Unicode;
   - three levels of directories, and 150 files in one directory.
   
   Ours lists the same names as mtools and reads the same bytes.
2. **Ours changes it:**
   - directories made, with long names;
   - files written over their end and past it;
   - files made longer and shorter;
   - a file moved into another directory, a directory moved with what is in it, a name's case changed;
   - a third of the 150 removed, and 60 more written.

   fsck.fat must find nothing wrong. mtools must list and read what ours meant to leave: each change's bytes are compared, and the moved directory's `..` is followed. A file written and removed must give all its space back.
3. **Ours formats a volume:** fsck.fat finds it whole. mtools fills it, and ours reads that. Ours writes to it, and fsck.fat and mtools agree again.

Then:
- FAT12's root holds 512 names and refuses the next;
- a file too big for the volume is refused and nothing of it stays;
- a volume in a partition from sector 2048, made by sfdisk as on a USB stick, is formatted and written by ours and read by mtools.

`fatcheck` found five mistakes, all fixed:
- names' bytes past ASCII were read as Latin-1, not as code page 437;
- a label was put in the boot sector but not in the root directory (fsck.fat wants both or neither);
- a new image file was not made as long as its volume;
- two mistakes in the check itself.

The fileserver's tests have four more: the store as any store, stamps that only grow (and after a remount), renames replacing as POSIX's, and a request through `serve`.

## Checked

- **`make fatcheck`:** `fat-check: 40 checks, mtools and fsck.fat agree` (and the crate's 16 tests).
- **`cd fileserver && cargo test`:** 61 tests, 5 of them new; the fileserver's coverage 89.5% (its floor 88: the first night run found it under, before the fifth).
- The full `make test64` is for the night.

## Not done

- **The service, and `/mnt`:** J67, with the shell's grants. That waits for the desktop lane's shell work tonight, so that the two do not change one file at once.
- **exFAT** (cards over 32 GiB are made exFAT): not FAT, and another item if wanted.
- Short names past ASCII are always written as `_`. Names are compared in any case only for ASCII letters, as most FAT drivers do for long names.
- A file's chain is walked on from the last place read or written. Going backwards through a big file walks it from the start each time. Linux keeps each open file's place; this can too, once the service is used.

## Testing note

| Do | You should see |
|---|---|
| `make fatcheck` | the crate's 16 tests pass, then `fat-check: 40 checks, mtools and fsck.fat agree` |
| `cd fileserver && cargo test fat::` | 4 tests pass |

Automated: `make fatcheck` (part of `make test64`).
