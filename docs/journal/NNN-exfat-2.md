# exFAT at /mnt, read only (exfat-2)

*Journal entry #NNN · exfat-2, written on TheJat-WSL, 2026-12-09. J119's second step, in the `files` lane; stacked on exfat-1 (whose entry, `NNN-exfat-1.md`, comes with it until that is merged).*

## Why

exfat-1 gave the `fat` crate an exFAT reader, tested on the host. Nothing on TheTaaJ used it: a stick formatted with exFAT, which is how most are sold, still left `/mnt` empty. This step serves it, read only, through the same `mnt` service and file protocol as FAT.

## What it is

- **`ExFatStore`** (`fileserver/src/exfat.rs`), a `Store` on `fat::ExFat`, beside `FatStore`.
  - `read_only()` is true, so every channel to it is read-only, and an open to write is refused at once (EROFS).
  - A change asked for anyway is refused as the read-only stores (`/proc`, packages) refuse it: `ReadOnly` for a file or a name that is not there, `IsDirectory` for writing a directory, `Exists` for a directory made where one is, `NotFound` for removing or renaming what is not there. `chmod`, `chown` and `utimes` are refused too, where other stores accept them and forget them.
  - Listing is in name order, as `FatStore`'s. Directories have size 0. A file's stamp is its time shifted up 16 bits, as on FAT; nothing changes it while the service runs.
  - Files show as mode 444, directories as 555.
  - A damaged volume's errors are `DiskError`. Errors only a writer can meet are `ReadOnly`.
- **`fat::exfat::is_exfat`**: whether a boot sector says `EXFAT   `. The reader's own boot check uses it too.
- **`taajfs::partition::find_fat`** takes MBR type 0x07 (`EXFAT_TYPE`), which exFAT shares with NTFS. GPT's basic data type was already taken. The caller looks at the boot sector, as it already did for GPT.
- **`mnt`** reads the volume's boot sector. `EXFAT   ` mounts an `ExFatStore`; anything else is tried as FAT, as before. A whole disk counts if either FAT's layout or exFAT's name is at sector 0.
  - It says `[mnt] ready: install.disk's exFAT at sectors 0 to 16439, 8004 of 8192 KiB free, at /mnt, read only`.
  - It warns when the volume's dirty flag is set (removed while in use).
  - With no volume it says `no FAT or exFAT volume on another disk`.
- **The builder moves into the crate**: the tests' exFAT builder is now `fat::exfat::make`, built for tests and with the feature `make`. The tests keep only the wrapper that writes `EXFAT_SAMPLES`. It still shares no code with the reader. `fileserver`'s tests use it through a dev-dependency.
- **`examples/exfatmake.rs`** makes mnt-test's volume: 8 MiB, 4 KiB clusters, labelled `TAAJEXFAT`. It holds `hello.txt`, `alongername.text`, `dir/note.txt`, `big.txt` (3,000 numbered lines, clusters apart and chained) and `straight.txt` (the same lines, contiguous, with no chain).
- **`tools/mnt-exfat-test.sh`**, run by `mnt64-test` and `aarch64-mnt-test` after `mnt-test.sh`'s FAT boots. It makes the volume with `exfatmake`, holds it to `fsck.exfat` if that is on the PATH, and boots twice:
  1. the volume as the whole disk, on virtio;
  2. an MBR with a type-0x07 partition at 1 MiB, on NVMe (virtio over PCIe on AArch64).

  Each boot types `ls /mnt`, `cat` of three files (one in a subdirectory), `wc` of both big files, then `write`, `mkdir` and `rm`, and `ls /mnt/dir`. The reads must give the bytes and counts; each change must say `the files are read-only here`. Then, on the host, the disk must be byte for byte the image it was booted with.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Choosing the store | `mnt` looks at the boot sector's name | Try FAT, then exFAT on failure: FAT's mount would give a FAT error for an exFAT volume, and a damaged exFAT volume would be reported as "not FAT" |
| Read only | The store says so (`read_only`), so the channels are read-only | Accept the open and fail each write: a program would learn at its first write, not at its open |
| `chmod` and the like | Refused (`ReadOnly`) | Accepted and forgotten, as writable stores without modes do: on a read-only volume nothing may look changed |
| The test volume | The crate's own builder (`exfatmake`) | `mkfs.exfat` with files copied in: filling an exFAT volume on Linux needs root (mount) or FUSE, and exfatprogs is not on the build machines |
| Where the test step lives | `tools/mnt-exfat-test.sh` in TheTaaJ, using the kernel's boot scripts | A third boot in `kernel64/scripts/mnt-test.sh`: that is TheKernel's, and the step needs `exfatmake` from this repository |
| MBR type 0x07 | Taken, and the boot sector decides | Skipped because NTFS shares it: an exFAT stick partitioned by Windows would not mount |

## Bugs

None in the code. One in how I ran it: the first `mnt64-test` stopped at `make -C bootloader` ("no makefile found"). The new worktree had only the kernel submodule checked out. After `git submodule update --init` it passed.

## How I checked it

- `cd fileserver && cargo test`: 91 passed, 5 of them new (`exfat::tests`):
  - listing and reading, names in any case, reads across clusters and past the end;
  - stat, stamps, times and modes;
  - every change refused with the right status, and the volume's bytes unchanged afterwards;
  - the protocol over the store;
  - a damaged volume's error.
- `cd fat && cargo test`: 30 passed, with the builder now in `make.rs`. Also `cargo test --features make`.
- `cd taajfs && cargo test`: 180 passed. `find_fat` finds a type-0x07 partition after a Linux one.
- `python3 tools/coverage.py fat`: 94.4%, floor 93.
- `make fatcheck` (exfatprogs on the PATH): `fat-check: 40 checks ...`, `exfat-check: 67 checks, fsck.exfat and dump.exfat agree (49 volumes of the tests', 6 of mkfs.exfat's)`. The builder's move changed none of its volumes.
- `make mnt64-test`: passed. After the FAT boots: `mnt-exfat: fsck.exfat finds exfatmake's volume clean`, then for each boot `[mnt] ready: install.disk's exFAT at sectors 0 to 16439` (`2048 to 18487` in the partition), `/mnt/big.txt: 3000 lines, 18000 words, 78000 bytes`, the same for `straight.txt`, `write: /mnt/made.txt: the files are read-only here`, the same for `mkdir` and `rm`, and `mnt-exfat: whole: read, every change refused, the disk unchanged` (and `parted`).
- `make aarch64-mnt-test`: passed, the same on AArch64.
- `make boot64-test`, `make aarch64-test`: passed (touched-parts' choice with `mnt64-test` and `aarch64-mnt-test`).
- `tools/lanes-check.py`: OK. `tools/ready-check.py` finds only the stacked journals: this entry, exfat-1's, and lanes-1's and spawn-1's from the base.

## Not done

- **Writing exFAT**: the next step.
- **ext4 and NTFS, read only**: J119's next items.
- **A read-only disk** (a stick's lock switch) is still not mounted, though exFAT needs no writes. `mnt` checks this before looking at the volume.
- **NTFS behind type 0x07** is not mounted. `mnt` tries it as FAT and says why it is not FAT.
- **exfatprogs is still not on the build machines.** `mnt-exfat-test.sh` needs none of it, but with it the test volume is held to `fsck.exfat` first.

## Testing note

- `cd fileserver && cargo test exfat`: "5 passed".
- `make mnt64-test`: after the FAT boots, `mnt-exfat: whole: read, every change refused, the disk unchanged`, `mnt-exfat: parted: ...`, then `mnt64-test passed`.
- `make aarch64-mnt-test`: the same on AArch64.
