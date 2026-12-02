# TaajFS version 8: checked blocks, big files, owners and symbolic links

*Journal entry #282 · J74, J75, J76, half of J77 (symbolic links) and E1, in one branch (`taajfs-8`), stacked on `net-4`. Written on TheJat-WSL/ci. The `taajfs` lane's waves 1 and 2, except hard links (now J109).*

## Why

- **J74.** A block that came back wrong from the disk was read as if it were right. Copy-on-write keeps the volume whole across a power cut, but it can't tell a block the disk got wrong.
- **J75.** A file's size was 32 bits and a volume at most 2^20 blocks of 4 KiB, so 4 GiB. A real PC's disk, and a big file, need more.
- **J76.** `stat` made up the owner, group, mode and two of the three times. `make`, `cp -p`, `tar` and `chmod +x` all need them kept.
- **J77.** Build systems and `make install`s make symbolic links.
- **E1.** With checks on every block, damage is finally *found*, so it needs something that finds all of it and repairs what it can.

The user chose (2026-12-01) all of it except hard links, which need an inode table: a new item, J109. The design note's open questions took its recommended answers: one version (8) for all four items, access times off by default, CRC32.

## What it is

### The format (version 8)

- **A pointer is 12 bytes:** the block's number (u64) and the CRC32 of what is in it. A block is checked against its parent's pointer whenever it is read, as ZFS does. A block can't vouch for itself: a sum stored in the block would also be right in a block written to the wrong place.
- **The superblock** keeps its 36 bytes, with version 8 in them, so versions 1 to 7 refuse it. Past them come the root's and the free map's pointers, the block count as u64, and a CRC32 of the whole superblock: 72 bytes.
- **JAF8 directory blocks:** 64-byte slots (a 40-byte name, a pointer, a kind), 63 to a block; a long name takes a second slot.
  - A directory's owner, group, mode and times are in the header of its *first* block, so a directory needs no inode and lookups cost no extra block.
- **JAI8 inodes:** size u64, kind, owner, group, mode, the modified, changed and accessed times, a link count (always 1), and a depth of index:
  - 0: up to 334 pointers straight to data;
  - 1: to index blocks of 341 pointers each;
  - 2: two levels of those.
  
  A symbolic link's target is kept in the inode itself.
- **JAH8** (hashed directories, at most 256 buckets) and **JAM8** (the free map, up to 256 chunks, so about 32 GiB) use the new pointers.
- **Holes:** at version 8 a pointer to block 0 is a hole. It reads as zeros and costs no block, so a file at 5 GiB on an 8 GiB volume costs only what was written. An index block that is all holes is itself a hole.

### Raising a volume

As with every version, a volume is raised in place. The file service raises a disk it mounts to 8. From then on, every block it writes is in the new layouts and summed.

- A block written by an older version has no known check. Its new parent's pointer says 0, *unchecked*, until the block itself is written again. Summing every old block at the first change was tried first, and it failed: see *Bugs met*.
- `tfstool fsck --upgrade` (`Volume::upgrade`) writes every block of the tree again in version 8's layouts, so an old volume gets every check.

### The API (J75, J76, J77)

- **64-bit sizes and offsets** run through `FileInfo`, `read_at`, `write_at`, the store and the protocol.
  - `put_at` makes a file with data at an offset; `truncate` cuts or grows one in place. Each is one commit.
  - The free map in memory is now a bitmap, laid out as the map is on the disk.
  - `format8` makes a version-8 volume straight away.
- **Metadata:** `metadata(path)`, `set_mode`, `set_owner`, `set_times`. Each is one commit, and moves the changed time.
  - A directory's modified time moves when a name in it is added, removed or renamed, as POSIX says, and not when something below it changes.
  - `keep_access_times` is off by default: a read writes nothing.
- **Symbolic links:** `symlink(path, target)` and `read_link`. TaajFS never follows a link itself:
  - a path through a link is NotDirectory;
  - reading or writing a link is IsLink.
- **Following links is the client's job.**
  - When a path runs into a link, the file service answers Link, with how much of the name it used and the link's target. The client (`taaj::files`) goes on from there through the program's *own* mounts, so an absolute target means what it does to the program (J62's per-program namespaces). After 8 links it gives up with ELOOP.
  - `stat` follows a link; `lstat` and `readlink` don't.

### The protocol and libc

- **STAT** now says the owner, group, mode, changed and accessed times and the link count: 57 bytes. A service that keeps none of these sends the old 25, and the client fills in defaults.
- **New operations:** CHMOD, CHOWN, UTIMES, SYMLINK, READLINK. A store with no metadata (`/tmp`, `/proc`) accepts and forgets them. It refuses links.
- **libc:**
  - `stat`, `lstat` and `fstat` fill `st_mode` (with S_IFLNK), `st_uid`, `st_gid`, `st_nlink` and the three times;
  - `chmod`, `fchmod`, `fchmodat`; `chown`, `lchown`, `fchown`, `fchownat`;
  - `utimensat`, `futimens`, `utime` and `utimes`, now *with* times (they used to refuse with EPERM);
  - `symlink`, `symlinkat` (EPERM where links aren't kept), `readlink`, `readlinkat`;
  - `mkdir`'s mode.
- `ls` shows a link and its target; `cp -r` copies a link as a link.

### E1: fsck

`taajfs::check` checks the whole volume block by block:

- both slots;
- every block of the live tree: its magic, bounds, check, loops, depth, counts and sizes;
- links and kinds;
- the free map against what the tree actually reaches: blocks lost, and blocks in use but marked free.

It reports each problem with its path and goes on past damage.

**Repair** is made of ordinary copy-on-write commits:

- an entry whose subtree is damaged is removed;
- a directory that is partly unreadable is written again with what can be read;
- a size the directory has wrong is set to the inode's;
- the free map is written again from the tree, which frees lost blocks;
- if the live tree can't be read from its root, the other slot's tree becomes the volume's.

**`tfstool`:**

- `dump` reads every layout from 1 to 8 through the same walker, and is unhealthy (exit 1) when anything is damaged.
- `tfstool fsck IMAGE [--repair] [--upgrade]` exits 0 when clean, 1 when it found problems, and 2 when the image can't be checked or wasn't repaired.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where a block's check lives | In the pointer to it (12-byte pointers) | In the block itself: a misdirected write carries a right sum. A table of sums: one more structure to keep in step |
| Which checksum | CRC32 (partition.rs already has it) | BLAKE2s (the crypto crate has it): no attacker to stop here, and it costs more. Fletcher: weaker for little gain |
| One version or several | One, 8, for J74-J77 and E1 together | 7 for metadata, 8 for checksums: two format changes and two raising paths for one lane's work |
| A directory's metadata | In its first block's header | An inode per directory: every lookup through a directory would read one more block |
| Old blocks at the first change | Pointed to unchecked (0) until written again; `fsck --upgrade` to sum them all | Summing every old block then: the first write into a big old file read all of it, and timed out (see Bugs met) |
| Who follows a symbolic link | The client, from a Link answer | The file service: it can't see the program's own mounts (J62), so an absolute target would mean the service's root, not the program's |
| Access times | Off unless asked for (`keep_access_times`) | On: every read would be a commit |
| Hard links | A new item, J109 (an inode table, version 9) | In this version: a directory entry points straight at an inode's block, and copy-on-write gives a changed inode a new block, so a second name would keep the old file |
| Block numbers in memory | Still u32 (the free map's index); u64 on the disk | u64 everywhere now: the map's one level of chunks holds about 32 GiB, so wider numbers buy nothing until the map grows a level |

## Bugs met

- **Writing into a big old file gave EIO.** The first version of stage 2 summed every older-layout block a change pointed to. times.c's first write into its 300 MiB file read all 77,000 data blocks, one request each, and that took longer than init lets the file service go unanswered. Now those blocks are pointed to unchecked until they are written again, and a host test counts the reads.
- **A renamed entry in a hashed directory couldn't be found by its new name.** It stayed in its old name's bucket. This was J72's bug (entry 230), found by stage 4's tests.
- **A damaged file couldn't be removed.** The commit walked into the damage and failed for good, and a failed change rebuilt the free map by walking the tree, which stopped at the damage with the map half built. Now what can't be read is passed over, its blocks are left marked used (lost until an fsck frees them), and a failed change restores the map from a copy.
- **Opening a symbolic link opened the link.** The file service's OPEN looked up the path, found a symlink, and opened it as a file, so reads on the handle answered Link and libc said ELOOP. Opening or watching a link now answers Link, and the client follows it.
- **The tests that read the disk image** (`make`, `pipe`, `kill`, `boot`) failed: tfstool's dump read raw blocks in the old layouts only. It now reads all of them through fsck's walker.
- **clib expected `utimensat` with a time to refuse.** It now sets the time, and the check was turned round.
- **fsbench: "the file service stopped before answering"** on a big READ_INTO. The kernel said OutOfMemory when the file service mapped the 8 MiB the client sent. It came from memory-4's K93: a 2 MiB-aligned mapping is made of big pages, but an earlier mapping of 4 KiB pages in the same window leaves its emptied page table behind, and a big page there failed AlreadyMapped. Version 8 only moved the file service's mappings to where this happens. A big page is now used only where the window is empty; elsewhere the 4 KiB pages go into the table that's there. Freeing that table instead could leave stale paging-structure caches pointing at a reused frame.
- **ground: "a stack overflow is caught on the signal stack" failed**, from ipc-3 (K63) on, not from this branch. A handler's first `write` built libc's descriptor table on the signal stack. That nests three calls with a message's room each, and a message is 16 KiB since K63, so building it took more than the 16 KiB signal stack. libc now builds the table when a handler is set, and SIGSTKSZ is 64 KiB so a handler can do I/O. Both fixes were made on `ipc-3` and merged up through every branch above it.
- **`times-test.sh` looked for the time at the end of the dump's line.** At version 8 the mode and owner come after it.

## How I checked it

- **Host:**
  - **taajfs (149 tests):**
    - each layout written and read back;
    - damage (a flipped byte anywhere) is an error, never data;
    - power cuts at version 8, and mixed volumes;
    - a 5 GiB file on a sparse 8 GiB volume, holes, truncate, the limits below 8;
    - metadata kept through renames and commits;
    - links never followed by the volume;
    - check and repair of every kind of damage, and upgrade.
  - **tfstool (11):** dump and fsck of each layout and of damaged images.
  - **fileserver (67):**
    - modes, owners and times kept and said;
    - a path through a link, or ending in one, answered with the link;
    - opening a link.
- **Boot tests by hand:**
  - all passed: `times64-test` and `aarch64-times-test` (73 checks; the host reads TheTaaJ's writes and writes the newest file), `make64-test`, `aarch64-make-test`, `pipe64-test`, `kill64-test`, `boot64-test` (each dumps the disk clean at version 8 afterwards), `fsbench64-test` (both machines), `ground64-test`, `tcc64-test` (clib's 206 checks), `aarch64-test`, `install64-test`, `watch64-test`, `conformance64-test`, `aarch64-conformance-test`, `basics64-test`, `stick64-test`, `cxx64-test`, `http64-test`, `tcp64-test`, `languages64-test`, `ab64-test`, `crash64-test`, `power64-test`;
  - ipc-3, with its fix: `ground64-test`, `aarch64-ground-test`, `conformance64-test`, `aarch64-test`, `pipes64-test`.
- The full `make test64` is for the night.
- **times.c** gained 30 checks (73 in all):
  - modes, owners and times kept, and forgotten on /tmp;
  - links followed by libc: relative, absolute, through a directory;
  - ELOOP, lstat, readlink;
  - unlinking a link;
  - EPERM on /tmp.

## Not done

- **Hard links: J109.**
- **Nothing enforces owners or modes.** They are stored and shown; enforcing them waits for users (K108).
- **Block numbers are u32 in memory**, so a volume holds about 32 GiB until the free map grows a level.
- **Speed.** CRC32 is a byte-at-a-time table, about 600 MB/s. On the host, an 8 MiB read is 14 ms at version 8 against 2 ms at 7. Slicing-by-8, or the CPU's CRC instructions, would fix most of that.
- **Old blocks stay unchecked** until written again, unless `tfstool fsck --upgrade` is run on the image.
- **No fsck on TheTaaJ itself:** it runs from `tfstool` on the host.
- **shell.rs** (MaK's file) gained a Symlink arm, a one-word change, so a `match` stays whole.

## What I learned

The hard part of checksums wasn't checking them: it was what to do with the blocks that came before them. Every answer that summed old blocks eagerly met a file too big to read at once.

Symbolic links came down to the same question as K56's namespaces: whose view of the tree? Only the program knows its own mounts, so the file service just says where a link points, and the client follows it.

## Testing note

Start: `make run64`. There's no `ln` program yet, so links are made by programs (libc's `symlink`), as times.c does.

| Type | You should see |
|---|---|
| `ls -l /` | the names, sizes and times as before (the disk was raised to version 8 at mount) |

On the host, after a run: `tools/tfstool-rs/target/release/tfstool fsck build/taaj-disk.img` should say the volume is clean (exit 0); `tfstool dump` shows `format version 8` and each file's mode and owner.

Automated: `make times64-test` (links, modes, owners and times, 73 checks), `make fsbench64-test`, `make test64`.
