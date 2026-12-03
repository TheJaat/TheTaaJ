# Hard links: TaajFS version 9

*Journal entry #NNN · J109, in a branch (`taajfs-9`) stacked on `files-1`. Written on TheJat-WSL/ci, the night of 2026-12-03 (the user asleep, building the planned items while MaK-WSL's night test ran). K184, the other item planned for this branch, waits: its keys need users (K108, `files-2`) and the key service (K182).*

## Why

Since `taajfs-8` (entry 282) a file could have a symbolic link to it, and not a second name. `link` failed with EPERM, and anything that makes a second name - a build system, a package being unpacked, `ln` itself - had to copy instead. Entry 282 wrote down why version 8 could not do it: a directory entry points straight at the block of the file's inode, and copy-on-write gives a changed inode a new block - so a second name would keep pointing at the old inode, and removing one name would free blocks the other still uses.

## What it is

- **The inode table** (`taajfs/src/volume.rs`, its "hard links" part): a directory in the root, hidden from every listing and unreachable by any path (its name begins with the DEL byte, which no path may hold), whose entries are the files that have more than one name - each named by its number in hex, and each an ordinary file entry, pointing at the inode with its check.
- **A name of such a file** is an entry of a new kind, TYPE_LINKED, holding the number. Looking a name up gives the file the table has (`find` resolves; `find_name` gives the name as it is).
- **A file with one name is as before**: no extra read, no change on the disk. At its second name (`Volume::link`) its inode moves into the table under a new number, its link count 2 - the count every version-8 inode already had room for - and both names become that number.
- **A write through any name** - a write, a truncation, new metadata - is written to the table's entry, so every name sees it (`rewrite_path_from`: an entry written over a linked name goes to the table instead).
- **Removing a name** takes one from the count; at the last, the table's entry goes, and with it, at the commit, the file's blocks. A rename over a linked name does the same for the name it replaces; renaming one name of a file onto another of the same file does nothing, as POSIX says.
- **The tree's own walks** - the free map's changes, the walk that rebuilds it, the walk an upgrade makes - see the table as the directory it is, and a linked name as owning no blocks.
- **Version 9**, raised in place at the first link, as every version is: older code would take a linked entry's number for an inode's block.
- **The check** (`check.rs`): every number a name has is in the table; every file there has a name; its count is how many. Repair removes a name whose file is gone and a table file with no name, and writes a wrong count.
- **Through the system**: the file protocol's LINK (request 24; the second path where a WRITE's data goes, as RENAME's), a new status NotPermitted (EPERM) where a store has no hard links - /tmp's files in memory, a FAT volume; the node layer resolving both paths through the client's places and telling watchers of the new name; `taaj::files::link` (CrossMount across services); libc's `link` and `linkat`; `ln` (and `ln -s`); `tfstool link`, its dump showing the table and link counts.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the table lives | A hidden directory in the root | A tree of its own from the superblock (entry 282's note): a new superblock layout, and the free map's diff, the walks, the check and repair all taught a second tree. As a directory, all of them see it already |
| Which files are in it | Only those with two or more names | Every file numbered: a read more for every file, and every directory of every volume written again |
| Writes through a name | Redirected where the path is rewritten | At each operation (write, truncate, metadata...): one place cannot be forgotten by the next operation added |
| A directory | Refused (EPERM) | As Unix: two parents is a loop waiting |
| /tmp and FAT | NotPermitted | /tmp's store would need shared data and its sizes counted once - its own change |

## Bugs

- **A write through either name made the count 1 again.** Every inode written for a changed file was a new one with one name, and the volume's upgrade wrote them the same way. Found by the first test that wrote through a link and then looked at the count; the count now goes with every rewrite of an inode (`write_inode8_as`).
- **A rename over a name in another directory relied on the new entry replacing the old where it stood**, which a linked name now sends to the table. A replaced name is taken out first, in both cases.
- **The check reported one dangling name of a file at a time**, so repair needed a round for each; it reports them all.
- **The whole-volume upgrade would have read a linked entry's number as a block** - found reading the walks before writing anything.

## How I checked it

- **Host:** `taajfs` 160 tests (151 before), among them: a second name is the same file (written, truncated, metadata, through either; listed with the file's size; the table not listed); a file goes with its last name, every block given back; what cannot have a second name; a linked name moved and replaced; a symbolic link with two names; an inode of an older layout raised by its second name, and the volume upgraded after; several numbered files; a wrong count found and repaired; names and numbers that do not agree, found and repaired; and **a power cut at every write of link, link again and unlink**, the volume mounting and checking clean each time, every name's count right. Every commit in a test is checked against a free map walked from nothing. Coverage 95.2% (floor 95). `fileserver` 71: LINK through the node layer, from an opened directory, watchers told; /tmp's NotPermitted. `tfstool` link, dump and fsck on an image.
- **Boot tests:** boot64, boot64-uefi and aarch64-keys type, on the disk: `write barn hay`, `ln barn hut`, `append hut thatched`, `cat barn`; `rm barn`, `append hut roof`, `cat hut`; `ln docs hut2` (is a directory); `ln hut tmp/hut` (not under the same mount); `rm hut`, `cat hut` (no such file).

## Not done

- **K184** (encryption per file or per user): its keys come from users (K108) and the key service (K182) - after `files-2`.
- **Hard links on /tmp and FAT** (NotPermitted, EPERM).
- **The installer** copies a file once per name: an installed system has the same files, each name its own.
- **`linkat`'s flags** (AT_SYMLINK_FOLLOW): none taken; a symbolic link is linked itself, as Linux does by default.

## What I learned

The design note in entry 282 had the right idea - numbers instead of blocks - and the wrong place for it. A second tree beside the first is a second everything; a directory in the first is nothing new. The bug the tests found first was the one the design was about all along: a new inode for every change, which is what copy-on-write is.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `write a one` then `ln a b`, then `append b two` and `cat a` | `one` and `two` |
| `rm a`, then `cat b` | still both lines |
| `ln docs d2` | `ln: docs as d2: is a directory` |

Automated: `cargo test` in `taajfs/` and `fileserver/`; `make boot64-test`.
