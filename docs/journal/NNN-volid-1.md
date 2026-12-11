# A TaajFS volume id - version 20 (volid-1)

*Journal entry #NNN · volid-1, written on TheJat-WSL, 2026-12-10, promised to MaK-WSL (their mailbox 101, the coordinator's 19). In the `taajfs` lane; on inline-1.*

## Why

usbstorage finds the system's stick by the boot disk's MBR signature or GPT GUID. That describes the disk, not the volume:
- a TaajFS image copied to another disk keeps no identity;
- a partition moved keeps none either;
- two images made from one stick image are the same to it.

A volume id, kept in the volume itself, goes wherever the volume goes.

## What it is

**Version 20** (`VERSION_VOLUME_ID`, now `VERSION_NEWEST`), feature `FEATURE_VOLUME_ID` (16) in the features word.

- **Where the id sits** (for the loader and usbstorage to read):
  - **Block 0 or block 1:** the live superblock slot, the one with the higher generation whose checks hold.
  - **Byte 72, 16 bytes:** the id. That is right after version 8's extension (`SUPER8_SIZE`, 72 bytes).
  - **Byte 88, 4 bytes:** a CRC32 (TaajFS's `block_check`, IEEE) of bytes 0 to 87. 92 bytes in all, inside one 512-byte sector.
  - **The feature bit:** the superblock's word at byte 28 (the features word, little-endian) has bit 16 (0x10) set, and the version at byte 4 is 20 or more.
  - Without the bit, the 20 bytes are not an id. All zeros is never one.
  - Both slots hold the same id once it is written.
- **The check:** a slot whose id does not match its CRC is not trusted (`Superblock::block_is_valid`), like any damaged superblock; the other slot is used.
- **Written:**
  - **By `tfstool mkfs`:** a random id from the host's `/dev/urandom`. `--volume-id HEX` gives one (32 hex digits, dashes allowed). `--no-volume-id` gives none: a version-1 image as the C tool makes, which `crosscheck.sh` now asks for.
  - **By the file service, only for a volume that has none:** at its first change (`Volume::change` calls `id_first_use`), from the kernel's random source (`fs`'s `new_volume_id`, `set_volume_id_source`). Never at mount, never by a read, never on a read-only channel, which no write passes. A random source that gave nothing (all zeros) gives no id that time, and the change is not refused for it.
  - **By `Volume::set_volume_id`:** version 20 and the id in both slots, two commits with the tree unchanged, as every raise.
- **Kept:** every commit builds its superblock from the last one (`..self.sb`), so the id goes through every change, a resize, copies, snapshots and a roll back. Repair commits the same way, and gives no new id while it repairs.
- **Changed on purpose:** `tfstool clone-id IMAGE [HEX]` gives a copied image a new id, so two copies of one image can be told apart.
- **Said:**
  - by `tfstool dump` ("volume id: 8-4-4-4-12 hex", and "a volume id" among the features);
  - by the file protocol's SPACE, 16 bytes after its 36 (zeros for none). A client of before reads the first 36: `Space::decode` was written to take a longer answer. So the id needs no new request number;
  - by libc's `statvfs`, `f_fsid` being the id's first eight bytes (it was 0).

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where | In the superblock after version 8's extension, with its own CRC32 | In a file of the tree: a loader would walk the tree; in the old 36 bytes: no room |
| Its check | A CRC32 of everything up to it | None: a damaged id would be read as another volume's |
| A copy told apart | `tfstool clone-id IMAGE [HEX]` | `mkfs --new-id`: mkfs makes a volume, not a copy; a new id at each mount: not the volume's for life |
| When the file service writes one | At the first change of a volume without one | At mount: a disk only plugged in would be rewritten (inline-1's rule) |
| Said to programs | SPACE's answer, 16 bytes more | A new request: SPACE already says what a volume is |
| mkfs's default | A random id (version 20) | None unless asked: every image made would have none |

## Bugs

1. **mkfs could not mount the image it had just made.** Evidence: "mkfs: no valid superblock in either slot". Cause: the image is made with `File::create`, open for writing only, so the mount's first read failed. Fix: the id is written after the image is sized, on the image opened again for reading and writing (`open`).
2. **The fileserver test's volume was version 1,** which the file service's mount has always raised to 8 (`allow_times`, `allow_free_map`, `allow_checksums`), so "nothing written at mount" failed for a reason older than this branch. The test now starts from version 18, as inline-1's does.
3. **Checked that the tests can fail:** with the feature bit left out of the commit, the three id tests failed at once.

## How I checked it

- `taajfs`: 281 tests, 3 new:
  - one id through changes, a resize, copies, a snapshot and a roll back, a remount and a repair, in both slots; replaced on purpose; an id not what was written making its slot untrusted;
  - the first change giving a volume its id, a mount and reads writing nothing, and no id without a source;
  - a power cut at every write while a volume is given its id: no id and no change, or the id.
- The every-version check test now builds 20.
- `fileserver`: 105 tests, 1 new: a version-18 volume read every way, SPACE asked and a read-only write refused, its blocks byte for byte; the first change giving it its id, which SPACE says, after a remount too; a client of before reading SPACE's first 36 bytes.
- `tfstool`: 12 tests, 1 new: two mkfs, two ids; one given; none, at version 1. `make tfscheck`: crosscheck and gpt-check passed.
- By hand: `tfstool mkfs` twice gave two ids; the given one sat at bytes 72-87 with its CRC at 88 (`od`); `clone-id` gave a copy a new one, and fsck was clean.
- Read as a loader would, with Python's zlib: both slots of a fresh image say version 20, features 0x10, the id at bytes 72-87, and a CRC at 88 that zlib's crc32 of bytes 0-87 agrees with.
- Boot tests, one at a time under the lock: boot64 and aarch64 (all `touched-parts` names), and kill64, mnt64 and fstools64 (every test disk is now made at version 20 with an id; SPACE through `df`): each passed. boot64's disk after the boot: "features: small files in their inodes, a volume id", and its id.

## Not done

- **The loader and usbstorage** (MaK's) do not read the id yet: where it sits is above.
- **FAT volumes** answer SPACE with no id; their 4-byte serial could be said there.
- **An id for the install medium's volume** is written by tfstool when it is made; one a user copies is told apart only by `clone-id`.

## What I learned

- A field kept in a struct that every commit copies (`..self.sb`) follows every path that commits, which is most of what "for life" needed.

## Testing note

- `cd taajfs && cargo test`: "281 passed". `cd fileserver && cargo test`: "105 passed". `make tfscheck`: "crosscheck passed", "gpt-check passed".
- boot64, aarch64, kill64, mnt64, fstools64: each "passed".
