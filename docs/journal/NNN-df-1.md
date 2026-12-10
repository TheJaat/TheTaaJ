# How full a volume is: SPACE, statvfs and df (df-1)

*Journal entry #NNN · df-1, written on TheJat-WSL, 2026-12-09, in the night the user asked for all of the day's items to be worked. K227's `df`, which MaK-WSL's sysinfo-1 left to the files lane (mailbox 19). Stacked on copies-1, the tip of the files lane's stack, whose requests 30 to 34 come before this one's 35.*

## Why

No program on TheTaaJ could learn how big a volume is or how much room is left:
- the file protocol had no request for it (STAT is per file);
- libc's `statvfs` and `fstatvfs` said ENOSYS;
- there was no `df`.

A program about to write a big file could not check first. A person whose write failed with ENOSPC could not see why.

## What it is

- **SPACE, request 35** of the file protocol (`idl/files.idl`, its line in `idl/abi.lock`, and the Rust, C and page made from them by `make idl`).
  - It is asked of a path, and goes to the volume the path is on, as STAT does.
  - Its answer is `protocol::Space`, 36 bytes: the block size, the blocks, the free blocks and those a program may have, the longest name, and flags. A longer answer is read, so a later service may say more after it.
  - The service sets `SPACE_READ_ONLY` when the channel the request came on can only look, or the store is read-only.
  - A channel for reading may ask it. It goes through `answer_request`, so an open directory's channel (`fstatvfs`) answers it too.
- **`Store::space`**, NotSupported unless a store says:
  - **TaajFS:** the superblock's blocks and the free map's count. Every free block is available: TaajFS keeps none back, since a commit that would not fit is refused (Full) and the volume is left as it was.
  - **FAT:** its data clusters and the free ones (FSInfo's count, or the table counted once).
  - **Files in memory, `/proc`, `/dev` and the packages** say nothing, rather than a made-up size.
- **The client:** `Files::space(path)` and `File::space()`; `Space` and `SPACE_READ_ONLY` are exported.
- **libc:** `statvfs` and `fstatvfs` in `libc/src/statvfs.rs`, in place of `users.c`'s ENOSYS stubs. `sys/statvfs.h` says so.
  - `f_files` and `f_ffree` are the blocks, as btrfs says, since TaajFS has no table of files. `f_flag` has ST_NOSUID always (no program runs as its file's owner here) and ST_RDONLY when SPACE says read-only.
  - A store that cannot say is ENOSYS.
- **`df`** (`libc/programs/df.c`): a C program on `statvfs` alone. It shows each volume's size, used, available and part used, in KiB or with `-h` in K, M or G.
  - With no paths: `/`, then `/mnt`, `/tmp` and `/system` when their numbers are not `/`'s. A program cannot read the namespace's mounts.
  - Asked about a volume that cannot say, it prints `(cannot say)`. A path that is not there is an error, and it exits 1.
  - Built and put on the disks with the other C programs (`C_PROGRAMS += df`, not `C_TOOLS`, which are held to GNU's output byte for byte). Its manifest gives it the look-only channels.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the numbers come from | A request of the file service, per volume | The kernel: it does not know what a file system holds |
| Its number | 35, after the files lane's 30-34 (query-1, index-tree-1, live-1) | 30: taken on those branches, and this one is stacked on them |
| A store that cannot say | NotSupported; ENOSYS from libc; `df` says "cannot say" | A size made up for files in memory (Linux's tmpfs has a size limit to say; TheTaaJ's has none) |
| Available blocks on TaajFS | All the free ones | Some kept back, as ext4's 5%: copy-on-write already refuses a commit that would not fit, whole |
| `f_files` | The blocks, as btrfs | 0: some programs divide by it |
| `df` | C, on `statvfs` | Rust on `Files::space`: then nothing would use `statvfs`, which ports need (Rust's std, LLVM) |
| `df`'s default list | `/` and the mount points whose numbers differ from `/`'s | A mount table request: the namespace is each program's own; written down for later |
| Read-only flag | Set by the service, from the channel | Each store's: the same channel rule would be written four times |

## Bugs

1. **My first SPACE test wrote with a constant the protocol does not have** (`protocol::DATA_MAX`). It did not build. The test now writes in 1 KiB pieces, which any message holds.
2. **Found in review: `encode` into a fixed-size array was converted twice** in `answer_request` (`get_mut`, then `try_into`), with the same error for both failures. `Space::encode` now returns the array, and the service copies it in. Proof: the tests pass, and the arm is three lines shorter.
3. **Found in review: a test module in `libc/src/statvfs.rs` would never run.** `make libc-test` compiles each file on its own with `rustc --test`, and this file needs `taaj`. The module was taken out. What it checked is checked on TheTaaJ by `mnt-test.sh`, through `df`.

4. **The test disks were too small for one more program.** Evidence: the first `mnt64-test` stopped before booting with `disk-room: build/mnt64.log.disk has 151 blocks free of 3072 ... its tests need 160 at least`. Cause: 12 MiB disks were near `TEST_DISK_MIN_FREE` already, and `df` goes on every one. MaK-WSL's sysinfo-1 had met the same thing and grown them to 16 MiB, as agreed in the mailbox. Fix: sysinfo-1's change, taken byte for byte: its three `TEST_DISK_BLOCKS` hunks in the Makefile, and in TheKernel the size checks of `ahci-test.sh`, `nvme-test.sh`, `usb-test.sh` and `aarch64-pci-test.sh`. The same lines changed the same way on both branches merge without a conflict, whichever comes first. Proof: the boot tests below.

5. **`df` said `(read-only)` after every volume.** Evidence: the second `mnt64-test` failed `df did not say /mnt's size`, and the log had `64511 3 64507 1% /mnt (read-only)`. Cause: `df` holds look-only channels (its manifest), so SPACE rightly says read-only *to it*; printed in a table, it read as the volume's state. Fix: `df` does not show ST_RDONLY. `statvfs` still says it, since it is true for the caller. Proof: the next run passes.

## How I checked it

- `cd fileserver && cargo test --release`: 95 tests, 3 new:
  - SPACE on TaajFS: the blocks, free blocks that fall by at least ten for a ten-block file and all come back when it is removed, the read-only flag on a look-only channel, NotFound for a missing path;
  - on FAT12, FAT16 and FAT32: three clusters taken by a three-cluster file;
  - in memory: NotSupported with no payload, and the payload's encoding both ways, a longer one read.
- `make idl` regenerated the protocol code; `idl-check` (with the C headers compiled).
- `df.c` compiled on the host with `-Wall -Wextra -Werror` and run beside GNU's `df -k /` and `df -h /`: the same numbers. `/nonexistent` is an error and exit 1.
- `make mnt64-test aarch64-mnt-test`, under the test64 lock. The shell types `df` and `df /mnt /tmp`, and the test checks three things:
  - `/mnt`'s size equals the KiB the `[mnt] ready:` line found;
  - `/`'s line is there;
  - `/tmp` says `(cannot say)`.
- The boot tests `tools/touched-parts.py` chose.

## Not done

- **Files in memory (`/tmp`) have no size.** RamStore could say what it holds against the memory left; written down, not guessed.
- **A mount table** a program could read (Linux's `/proc/mounts`). `df` finds `/mnt`, `/tmp` and `/system` by name.
- **`f_fsid`** is 0: TheTaaJ gives programs no device numbers.
- **K227's row** (`docs/items/era-22.md`) is not changed here: sysinfo-1 changes that file. This entry finishes K227's `df`.

## What I learned

- A protocol request that goes through the one function every request goes through (`answer_request`) works on every channel at once: the service's, an open directory's, a look-only one. Nothing more had to be written for `fstatvfs` than for `statvfs`.

## Testing note

- `cd fileserver && cargo test --release`: "95 passed".
- `make mnt64-test`: "mnt: whole: read, written, its size said by df, and clean by fsck.fat", the same for "parted", then "mnt64-test passed".
- `make aarch64-mnt-test`: the same lines and "aarch64-mnt-test passed".
