# taajfs-attrs-2: attributes on directories (TaajFS version 23) - J111's first part left

*Journal entry · MaK-WSL, 2026-12-24. TheTaaJ: taajfs (format, volume, check), fileserver (disk, ram), tfstool, attr, libc's xattr; TheKernel: attrs-test.sh. On main 1966dc74d (TheKernel 37e4c7d). J111's row said, checked 2026-12-12: "Left: directories' attributes, and values over 4079 bytes". Entry 1246 (rows-m5-2) counted J111 done on m5-all-1; this is what its row still listed.*

## Why

J111 (entry 358, attrs-1) gave files and symbolic links attributes, and left directories without: "their metadata lives in their first block's header, with no spare room". Haiku keeps a folder's window position, icon and view in attributes of the folder itself, and a copy of a folder tree loses them if a directory cannot hold any. `cp -r` and `tar` (`xattr`s) on Linux keep a directory's too.

## What it is

- **On the disk (TaajFS version 23).**
  - A version-8 directory's first block has eight bytes it never wrote. A JAF8 block's 63 slots of 64 bytes after its 56-byte header end at 4088; a JAH8 hashed index's 256 buckets end at 3128. The last eight bytes (`DIR8_ATTRIBUTES_AT`, 4088) now name the directory's **attribute block** and its CRC32, as a version-10 inode's spare bytes name a file's. 0 is none.
  - The attribute block is the one a file has ("JAA8"): the same limits, the same parser, the same checker.
  - Compile-time asserts in `format.rs` say that no slot and no bucket reaches those bytes.
  - The volume is raised to 23 before the first directory is given an attribute, by `raise_version` (both slots, the tree unchanged), as every version is. A volume whose files alone have attributes stays where it was. Code of 22 refuses a volume of 23 by its version; it would not see the block, and would give it to another file.
- **`DirMeta`** (`format.rs`): what a directory keeps of itself in its first block - its metadata, its modified time, and now its attribute block - is one value. It used to be a pair `(Meta, u64)`.
  - Every new copy of a first block is written from what the old one said. That covers a name added or removed, a bucket of a hashed directory, a directory hashed or written as a chain again, chmod, chown, utimes, a per-user key, a repair, an upgrade, and a block moved by a shrink.
  - So whatever kept a directory's owner and times now keeps its attributes too, without code of its own in each place. The compiler found every place that built or took apart the pair.
- **The volume.** `attributes`, `attribute`, `set_attribute`, `remove_attribute` and `set_attributes` now take a directory, and the root as "". Before, a directory had none and `set_attribute` refused it (IsDirectory).
  - A change is one commit: the new attribute block, a new copy of the directory's first block (its entries and buckets shared), and the directories above it.
  - The directory is changed now (`ctime`); its modified time stays.
- **Every walk reaches the block.** `chain_attributes` and `attribute_blocks` are the one place each walk asks:
  - the free map's walk (`mark_one_tree`), with the snapshots' directory;
  - the commit's diff (`changed_blocks`, which compares the two first blocks' attribute blocks), and `subtree_blocks` for whole directories gone or come;
  - the scrub (`Visit::Dir` pushes `Visit::Attributes`);
  - a shrink (`moved_dir` for a hashed index, `moved_chain` for a chain's first block);
  - the upgrade that gives every metadata block its copy (`attributes_copied`, now shared with files' attribute blocks).
  - `directory_chain` now keeps a hashed directory's `DirMeta` on the index's stand-in block, so its attributes are found as a plain one's are.
- **The check** (`check.rs`, `dir_attributes`) reads the block through its check and parses it. It also finds a block that is another's too, outside the volume, or on a volume older than 23.
  - What is wrong is the **directory's** problem (`Kind::Directory`), not a `Damaged` one. Repair writes the directory again with what of it can be read: its names kept, the attributes that cannot be read dropped (`repair_directory`).
  - A file whose attribute block is damaged is removed by repair. Doing that to a directory would lose everything under it for a window position.
- **Indexes hold files only.** A directory's attributes are in no index (J112), and a query names no directory.
  - A directory has no number in the inode table. Giving it one means a number kept in the directory and every rename, removal and snapshot keeping the names map true for it: a step of its own (Not done).
  - The check's index pass takes attributes from inodes only, so a directory with an indexed attribute is not a problem.
- **The file service.** The disk store passes directories and the root through (`check_directory`). `/tmp`'s `RamStore` keeps a directory's attributes as it keeps a file's, by path, under the key "" for the root. A rename moves them with everything under it already, and a removal drops them.
- **`tfstool`**: `attrs IMAGE DIR` and `setattr IMAGE DIR NAME TEXT` work on directories (the volume's calls). `dump` shows a directory's attribute block (`attributes in N`) on its first block's line, and says what version 22 and 23 may hold.
- **`attr`, libc**: no code change. The protocol passed directories through all along; the store said IsDirectory, and libc turned that into EPERM. Their comments and `sys/xattr.h`'s say what is kept now. (A changed libc header changes rustc's stamp: the first night test of this branch rebuilds the TheTaaJ rustc, about an hour - entry 358's lesson.)

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where a directory names its attributes | The first block's last 8 bytes, which no layout wrote | A slot of its own: one name fewer in every block, and a slot the parser would have to skip. The header: its 56 bytes are all used |
| Their block | The file's own "JAA8" | A layout of its own: a second parser and checker for the same values |
| How rewrites keep them | In `DirMeta`, with the metadata | A field read and written again in each rewrite: a dozen places, and the next rewrite added would drop them |
| A damaged directory attribute block | `Kind::Directory`: repair drops the attributes, keeps the names | `Kind::Damaged`, as a file's: repair would remove the directory and all under it |
| Indexes | Not for directories | Numbering directories: a number kept in the directory, and the names map kept true for it through every rename, removal and snapshot |
| Version | 23, raised only by a directory's first attribute | A feature bit: older code must be kept away entirely, and the version number is what does that |

## Bugs

None found in the code. One test was wrong at first, and taught something about version 22.

- **Evidence.** `a_damaged_directory_attribute_block_is_found_and_repair_drops_only_it`: the check found nothing wrong after the attribute block was damaged on the device. A `DEBUG` line in the walker showed the committed tree's `d` naming no attribute block.
- **Cause.** Not a bug: version 22's commit records (j115-3). The commit that wrote the attribute block lists it in its record. A block it lists that is not what it says makes that commit one a power cut tore, so the slot before it is mounted, and that slot has no attributes to be damaged. The test damaged a block of the newest commit.
- **Fix.** The test makes one more commit before it damages the block, as a disk going bad later would. The comment in the test says why.
- **Proof.** The test passes; the record's rule is the one entry j115-3 wants.

## Tests

The commands, run on the host. A full test was running on this machine, so each command was capped: `systemd-run --user --scope -p CPUQuota=100% -p IOWeight=10 -p MemoryMax=3G nice -n 19 ... -j 1`. No boot was run.

- **`cd taajfs && cargo test`: 420 tests of the library, 24 + 22 + 8 of `tests/`, all passed.** Every commit in a test build compares the free map kept up to date with one walked from the tree (`check_against_walk`), so each test below also checks the walks and the commit's diff against each other. The new tests (`volume.rs`, "directories' attributes"):
  - a directory and the root keep attributes across a remount; the volume stays 10 with files' attributes alone and becomes 23 at a directory's first; the same value again makes no commit; the directory's `ctime` moves and its modified time does not; the last one taken gives back the block;
  - they survive 300 names added (the directory hashed: its index names the same block), an attribute set on the hashed directory, the names removed again, chmod, chown, utimes, a rename into another directory, a snapshot (a clone of it still sees the old value) and a rename of the directory above; `set_attributes` copies a list exactly;
  - the block is given back when they are removed, and with the directory (the root's too); the free count is the same after a remount;
  - a damaged attribute block: `attributes` says Checksum, the names still read, the check says `Kind::Directory` on that directory with that block, and repair drops the attributes and keeps the file in it - for a directory and for the root;
  - a power cut at every write of a directory's `set_attribute` (old or new list, the file's bytes, the free map as walked), and at every write of the raise from 22 to 23 (version 22 with no attributes, or 23);
  - an older volume (version 1, raised to 2 by `make_directory`): reads, chmod and rename leave it below 23 and check clean; a directory of the old layout given an attribute is written in version 8's, and the volume becomes 23;
  - the block's place: the first block's last 8 bytes, and its check is the block's CRC32;
  - with copies (version 16's, as a feature of 23): both directories' blocks have their copies, a scrub mends a damaged one (mended 1, lost 0), a damaged one is read from its copy, and a snapshot's clone sees the list before;
  - queries: a directory with an indexed attribute is in no answer, and the check wants it in no index.
  - Changed fixtures: `everything_high` (the shrink tests) gives a hashed directory, a plain one and the root attributes before the snapshot and changes one after it, and `holds_everything` reads them in the live tree and the clone - so a shrink moves them, with and without copies, and through a power cut at every write.
  - Changed test: `what_attributes_cannot_be_is_refused_and_changes_nothing` no longer expects IsDirectory; a directory is refused a value too big and a bad name instead, and nothing refused raises the version.
- **Hand mutations**: each made by a script, the tests filtered to `directory` (39 tests) or the shrink test, the source restored after. Each was caught:

  | Mutation | Caught by |
  |---|---|
  | M1: the free map's walk does not mark a directory's attribute block | 10 tests failed (the walk is not the map kept up to date) |
  | M2: the commit's diff ignores a changed attribute block | 10 tests failed |
  | M3: the check never looks at a directory's attribute block | 6 tests failed (the block leaked, or the damage unseen) |
  | M4: a shrink does not move a chain's first block's attribute block | `a_shrink_moves_every_tree_past_the_new_end_below_it` failed |
  | M5: `put_dir_meta` writes 0 for the attribute block | 11 tests failed |
- **`cd fileserver && cargo test`: 244 + 3 tests, all passed.** `attributes_work` (both stores) now gives a directory and the root attributes, reads one back, is refused on a read-only channel, renames the directory and finds its own and its file's attributes under the new name, and takes one away.
- **`cd tools/tfstool-rs && cargo test`: 19 + 13 tests, all passed**; the new `setattr_gives_a_directory_and_the_root_attributes_and_fsck_passes`. (`make crypto-c-host` first: tfstool links crypto's C, which this tree had not built.)
- `make idl` and `make idl-check` (the ATTRS comment in `idl/files.idl` says what a directory has now).
- `cargo clippy --all-targets` of taajfs, fileserver and tfstool: 58 warnings in taajfs, all on lines this branch did not touch (checked by line against the diff); none new in the others.
- `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins` (x86_64): no warnings or errors.
- `python3 tools/journal-check.py`, `python3 tools/lanes-check.py`: passed.

## Not done

- **Directories in indexes and queries** (above).
- **Values over 4079 bytes** - the second half of this branch, below.
- `attrs64-test` checks `attr set docs a b` and `attr docs` on TheTaaJ and `tfstool attrs` of `docs` after, but it was not run here: it waits for the night test.

## Testing note

- On the host: `tfstool setattr IMAGE docs window 10,10`, `tfstool attrs IMAGE docs`; `tfstool dump IMAGE` shows `attributes in N` on the directory's first block; `tfstool fsck IMAGE` checks it.
- On TheTaaJ: `attr set docs window 10,10`, `attr docs`, `attr rm docs window`; `attr set / volume home` for the root's.
- Automated: `cd taajfs && cargo test` (the volume's and the check's tests); `cd fileserver && cargo test attribute`; `make attrs64-test` (in `make test64`) types `attr set docs a b` and `attr docs`.
