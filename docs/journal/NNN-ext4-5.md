# The orphan file and extended attributes on ext4 (ext4-5)

*Journal entry #NNN · ext4-5, written on TheJat-WSL, 2026-12-12. The coordinator's two items from ext4-4's Not done. Based on `ext4-4` (TheTaaJ a2478590); TheKernel unchanged.*

## Why

Two gaps were left after ext4-4, and both matter on every disk a current Linux makes:
- **orphan_file.** e2fsprogs 1.47 turns it on by default. ext4-3 refused to write a volume with orphan_present set, so a Linux cut off with a file open left a volume TheTaaJ would only read. ext4-4 kept TheTaaJ's own orphans on the classic list only, which is valid but not where Linux puts them.
- **Extended attributes.** They were never read or written, only given up with their file. TheTaaJ's file protocol has had attributes since J111 (ATTRS, ATTR_READ, ATTR_WRITE, ATTR_REMOVE), served by TaajFS and the RAM store; on ext4 they answered NotSupported.

## What it is

**1. The orphan file (`ext4/src/orphan.rs`).** The ext4-4 orphan code moved here from `attrs.rs`.
- **Layout.** The superblock names the orphan file's inode (s_orphan_file_inum, at 0x280). Each of its blocks is a run of 32-bit inode numbers ending in a tail: magic 0x0B10CA04, then a checksum. With metadata_csum the checksum is crc32c over the volume's seed, the file's inode number and generation, the block's physical number (64 bits), then the slots. That is Linux's `ext4_orphan_file_block_csum`. I confirmed the formula against the empty blocks mkfs.ext4 makes, and e2fsck accepts a slot written with it (How I checked it).
- **A file removed while open** (`orphan`) takes the first free slot and sets orphan_present (ro_compat 0x10000) in the same transaction. Without an orphan file, or with every slot taken, it goes on the classic list, as Linux's `ext4_orphan_add` does.
- **Let go or adopted** (`release_orphan`, `adopt`): its slot is emptied, or it comes off the list. orphan_present is cleared with the last slot.
- **At mount** (`clear_orphans`), on a volume that will be written, the list and (with orphan_present) the file's slots are read:
  - every orphan with no links is freed, and any other is just taken off;
  - the slots are zeroed, orphan_present cleared and the list ended, all in one transaction;
  - a slot naming an impossible or repeated inode, a block without the magic, or a wrong checksum leaves the volume read only and says why.
  
  A volume with orphan_present is therefore written now (`write.rs`) instead of refused.

**2. Extended attributes (`ext4/src/xattr.rs`).**
- **Read:** `attributes`, `attribute`. Both places Linux uses are read:
  - the inode's own space after its extra fields: magic, entries in the order they came, values packed from the end;
  - one block (i_file_acl): a 32-byte header (magic, users, blocks, hash, checksum), then entries sorted by index, name length and name.
  
  The block's checksum is checked. A value kept in its own inode (ea_inode) is Unsupported.
- **Written:** `set_attribute`, `remove_attribute`, each one transaction. The change is made to the list in memory, then laid out again:
  - the inode's space takes as many as fit, the newest moving to the block when they don't;
  - the block is written in place if it is the inode's alone;
  - a block shared with other inodes (users > 1) is copied first: the change goes into a new block of the inode's own, and the old one is counted down (its checksum set again);
  - an emptied block is given up and i_blocks moved;
  - entry hashes and the block hash are set as Linux's `ext4_xattr_hash_entry` and `ext4_xattr_rehash` set them, and the checksum as `ext4_xattr_block_csum`;
  - a volume without ext_attr gets it, as Linux's `ext4_xattr_update_super_block` does;
  - with no room in the inode's space or a block: the new `Error::TooBig`, nothing changed.
  
  Every namespace is read and kept: user, trusted, security, system and the ACLs.

**The file service (`fileserver/src/ext4.rs`).**
- **ATTRS, ATTR_READ, ATTR_WRITE, ATTR_REMOVE** are served on ext4. A protocol attribute `rating` is Linux's `user.rating`; other namespaces are not listed and are kept as they are.
- **Types are not kept.** ext4 has none, so a typed attribute written is read back as raw.
- **Limits and refusals follow TaajFS and the RAM store:**
  - all of a file's attributes must fit one ATTRS answer (TooBig);
  - a directory has none listed and takes none (IsDirectory);
  - a bad name is BadName, and a value its type doesn't allow is BadRequest;
  - a read-only volume says ReadOnly.

**The boot (`tools/mnt-ext4-test.sh`).** The first boot also types `attr set /mnt/hello.txt colour blue`, then `attr get /mnt/hello.txt colour`, which prints `626c7565` (raw, in hex). On the host, debugfs `ea_get` reads `user.colour (4) = "blue"` and e2fsck -fn stays clean.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where an orphan goes | The orphan file's first free slot, if the volume has one; else the classic list | The list always (ext4-4): valid, but not where Linux puts them on its own volumes |
| orphan_present | Set with the first slot taken, cleared with the last, in the same transaction | Left set for as long as the volume is mounted: TheTaaJ has no unmount to clear it, so a clean volume would always carry it |
| Which slot holds an orphan | Found by scanning the file when it is let go | Kept in memory per inode (Linux's i_orphan_idx): the file is a few blocks, and a scan can't go stale |
| Orphan slots without orphan_present | Not read as orphans | Freeing them: e2fsck takes them for damage there ("block 0 is not clean"), so they are not Linux's orphans |
| A shared attributes block changed | Copied into a block of the inode's own, the old counted down | Changed in place: every other inode sharing it would change too |
| Equal blocks shared | Never made (each inode gets its own) | Linux's mbcache sharing of identical blocks: a saving, not needed for a valid volume |
| Where a new attribute goes | The inode's space if it fits there, else the block | Always the block: Linux keeps small ones in the inode, and it costs no block |
| Protocol attributes on ext4 | `user.<name>`, read back raw (decided by the coordinator, 2026-12-12: an ext4 volume is shared with Linux and keeps Linux's meaning, untyped `user.*` bytes; typed attributes are a TaajFS feature) | Keeping TaajFS's type in another attribute or a prefix: a convention of ours for other tools to stumble on |
| Non-user attributes | Kept, not listed | Listed under their full names: the protocol's names have no namespace, and a TaajFS name `security.x` would mean something else |
| A full attributes space | `Error::TooBig` → TooBig (libc's ENOSPC) | `Full`: the store would answer "the volume is full" |

## Bugs

1. **The ext4 crate's own docs said it was read only.** The top of `lib.rs` still said "read only" and "Nothing is ever written", two branches after ext4-3 began writing. Now it lists what is written and where.
2. **A full attributes space would have said the volume was full.** The first `set_attribute` returned `Full` when the layout didn't fit, which the store answers as Status::Full ("no space on the volume"). The protocol says TooBig for a file's attributes. Fix: `Error::TooBig`, mapped to Status::TooBig. Found while writing the store, before a test ran.
3. **The orphan-file test read debugfs's version banner as a block number.** debugfs prints its banner on stderr, which the helper appends after stdout, so the last line wasn't the answer. Fix: the first line that parses as a number.
4. **A first draft of the full-orphan-file test let orphans go after a remount.** A remount frees them itself, so nothing was left to release. Fix: release in the same mount, and remount only to check that it frees the last one.

## How I checked it

- **`cd ext4 && cargo test`:** all 33 pass (4 unit, attrs 9, names 8, volumes 9, writes 3); about 4 minutes.
  - **`tests/attrs.rs`**, on mkfs.ext4's defaults (with an orphan file), metadata_csum,64bit asked for, and `-O ^orphan_file`:
    - `a_file_removed_while_open_stays_until_let_go`: the orphan is in the file (orphan_present set, list empty) or on the list. e2fsck -fy and our mount both free it and give the counts back, leaving neither mark.
    - `a_full_orphan_file_hands_the_next_orphan_to_the_list`: 1 KiB blocks and a one-block orphan file (254 slots). The 255th orphan goes on the list. e2fsck -fy says "Clearing orphaned inode" 255 times; our mount frees all of them, and e2fsck -fn is clean. Let go one by one in a mixed order, orphan_present stays until the last.
    - `orphans_another_writer_left_in_the_orphan_file_are_freed_at_mount`: the volume as Linux leaves it, made with debugfs plus a slot and checksum by hand. e2fsck takes it for an orphan, which proves the slot and checksum match Linux's. Our mount frees it with the same counts as e2fsck. orphan_present with an empty file is cleared too.
    - `attributes_are_kept_in_the_inode_then_in_a_block_as_linux_reads_them`: 5 volumes (default, csum-64bit, 1 KiB blocks, no metadata_csum, 128-byte inodes).
      - A small attribute goes in the inode (in a block with 128-byte inodes); two big ones make a block.
      - Values are replaced bigger, smaller and empty.
      - Refusals: too much is TooBig, an empty name is Name, a missing attribute is NotFound.
      - Removing them one by one gives the block back.
      - After each step e2fsck -fn is clean and debugfs `ea_list`/`ea_get` match ours.
      - Attributes debugfs made (user, security, trusted) are read by ours; a user one changed beside them leaves the others intact; a file with a block is removed.
    - `a_shared_attributes_block_is_copied_before_it_is_changed`: the block shared by two files (refcount 2). One file's change copies it (one block taken, the old one counted down to 1, each file's attributes as before plus the change). The other's then changes its own in place and frees it.
    - `a_cut_at_any_write_of_these_changes_leaves_them_whole_or_not_at_all`: 10 cases on each of the 3 volumes, each cut after every write (10 to 34 writes a case). New cases: an attribute in the inode (10 writes), a block made (16), a shared block copied (18), an attribute taken from a shared block (12). Removed while open is 14 writes with the orphan file and 12 without.
      - ext4-2's replay and e2fsck -fy each give names and attributes as before or as after.
      - Where the cut leaves the volume clean, our mount writes it (freeing any orphan), and e2fsck -fn is clean right after.
- **`cd fileserver && cargo test`:** 127 passed. New: `attributes_are_kept_as_linux_user_attributes` covers:
  - set, replace, list (raw), remove;
  - the refusals (BadRequest, BadName, TooBig, IsDirectory, NotFound, NoAttribute, ReadOnly);
  - ATTR_WRITE and ATTR_READ through `serve`;
  - `user.rating` and `user.tag` on the volume, then e2fsck -fn clean.
- **`tools/coverage.py`:** ext4 91.7% (floor 87), fileserver 88.6% (floor 88).
- **Boots, one at a time under the lock, all passed on their first run:**
  - mnt64 and aarch64-mnt: `attr set` and `attr get` on the ext4 volume; debugfs reads `user.colour`, e2fsck -fn clean;
  - boot64 and aarch64.

## Not done

- **Attribute types on ext4:** read back raw, as decided (Design decisions); typed attributes stay TaajFS's.
- **Values in their own inode (ea_inode):** volumes with it stay read only; one such value read is Unsupported.
- **Sharing equal attribute blocks** (Linux's mbcache): each inode gets its own; shared ones are read, counted and copied.
- **Directories' attributes through the protocol:** none listed, none taken, as the protocol says. The crate reads and writes them.
- **Making an orphan file** on a volume without one, or growing a full one: the list takes the rest, as in Linux.
- **Requests for MaK:** none; usbstorage, init and the registry are untouched.

## Testing note

- **`cd ext4 && cargo test`:** needs mkfs.ext4, e2fsck and debugfs (e2fsprogs 1.47.2 here; `orphan_file_size=1k` needs 1.47). getfattr is not needed: debugfs's `ea_list` and `ea_get` read the attributes with no root and no loop mount. About 4 minutes; the cut test is 2 of them.
- **`make mnt64-test`** (and `aarch64-mnt-test`): the ext4 step also sets an attribute with `attr` and reads it back.
