# taajfs-attrs-2: attributes on directories (TaajFS version 23) and values past one block (24) - what J111 left; a live query's difference from the changes (J113)

*Journal entry · MaK-WSL, 2026-12-24. TheTaaJ: taajfs (format, volume, check, query), fileserver (disk, ram, mounts, live, protocol), tfstool, attr, libc's xattr and fs_attr; TheKernel: attrs-test.sh. On main 1966dc74d (TheKernel 37e4c7d). J111's row said, checked 2026-12-12: "Left: directories' attributes, and values over 4079 bytes". Entry 1246 (rows-m5-2) counted J111 done on m5-all-1; this is what its row still listed.*

## Why

J111 (entry 358, attrs-1) gave files and symbolic links attributes, and left two things out.

- **Directories had none**: "their metadata lives in their first block's header, with no spare room". Haiku keeps a folder's window position, icon and view in attributes of the folder itself, and a copy of a folder tree loses them if a directory cannot hold any. `cp -r` and `tar` (`xattr`s) on Linux keep a directory's too.
- **A file's attributes all fit one 4 KiB block**, so no value was longer than 4079 bytes. Haiku keeps a file's icon (a vector icon, often 5-20 KB) and a mail's text parts in attributes; Linux's ext4 takes values up to a block, XFS and Btrfs up to 64 KiB, and `XATTR_SIZE_MAX` is 65536. A copy from such a disk lost the longer ones.

The two are separate commits: part 1 (directories, version 23), part 2 (long values, version 24).

J113 (entry 468, live-1) left "a difference worked out from the changes alone (it asks again whole)". A live query on a mailbox of ten thousand mails read all ten thousand matches' records and attributes again after each mail that came. Part 3, its own commit, works the difference out from the files the commit touched.

## What it is

### Part 1: attributes on directories (TaajFS version 23)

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

### Part 2: values past one block (TaajFS version 24)

- **On the disk.** An attribute list that does not fit one block is a **big list**. Its first block is "JAA9" (`MAGIC_BIG_ATTRIBUTES`):
  - a 16-byte header: the magic, how many attributes, the length of the list's bytes, and how many more blocks hold them;
  - room for 16 pointers (`ATTRIBUTE_MORE_MAX`, 12 bytes each, block and CRC32, as everywhere since version 8), whatever the count;
  - then the list's bytes, from byte 208 (`BIG_ATTRIBUTES_FIRST`): the same heads, names and values a JAA8 block has after its header, going on in the more blocks, the whole of each.
  - So a list holds 3888 + 16 x 4096 = 69424 bytes (`ATTRIBUTES_ROOM_BIG`), and a value up to 65535 bytes (`ATTRIBUTE_VALUE_MAX`, what a head's 16-bit length says; 4079 is now `ATTRIBUTE_VALUE_MAX8`).
  - The heads and names of a list must still fit 4088 bytes (`attributes_fit`): only values go past one block. So what ATTRS answers - the names - is never more than it was.
  - A list that fits one block is still written as JAA8. The volume is raised to 24 (`raise_version`, before the commit, both slots) only when a list first needs more; a volume of 23 stays 23 until then. Code of 23 refuses 24 by its version: it would read a JAA9 as a damaged block and not know its other blocks are in use.
- **Writing** (`write_attribute_list`): the more blocks first, then the first naming them with their checks, all as metadata (`write_meta`: with copies where blocks have them). One commit, as before.
- **Every walk reaches the more blocks**, through the one place part 1 made for it: `attribute_blocks`. From version 24 it reads the first block and returns it and those it names. A damaged first block, or a header that is wrong, is the first block alone, its others passed over (`lost_blocks`), as a damaged inode's are, so a walk, a repair's included, never stops at it. `file_layout8` takes a file's attribute blocks from it, so the free map's walk, the commit's diff and `subtree_blocks` get them with the file's index blocks. Then:
  - a shrink (`moved_attributes`) moves each more block, and writes the first again if it is past the end or names one that moved;
  - the upgrade to copies (`attributes_copied`) writes each more block again, then the first naming the new ones;
  - the scrub (`Visit::Attributes { first }`) visits the more blocks after the first, and never reads one as a header: a block of a list's bytes could start with "JAA9" by chance.
- **Quotas** (`Inode::charge`) count every block of the list. A 64 KiB value on many one-byte files would otherwise be space no quota sees: 17 blocks charged as 1.
- **The check** (`attribute_list`, for files and directories alike) reads and marks each block, checks the header, and refuses a big list on a volume older than 24. The block named in a problem is the one that is wrong.
- **What the file protocol carries.** A request is one message (16 KiB): its header, a path of up to 4 KiB, the name and the value. So `ATTRIBUTE_SENT_MAX` is 8 KiB, which always fits (a compile-time assert says so). `XATTR_SIZE_MAX` is now 8192 and `setxattr`/`fs_write_attr` say E2BIG past it. Values up to 64 KiB are written and read whole by `tfstool`. ATTR_READ answers a value as long as its answer holds (about 16 KiB); a longer one, written on the host, says TooBig. `/tmp`'s `RamStore` keeps what TaajFS keeps (`attributes_fit`).
- **`tfstool`**: `setattr` writes a long value; `dump` says what version 24 may hold.

### Part 3: a live query's difference from the changes (J113)

- **One file asked about alone** (`Volume::query_file`, `Store::query_file`): for the file at a path, each of its names under the query's directory and whether QUERY finds it there. It is QUERY's own answer worked out for one file, not a second definition of a match:
  - its keys as the indexes hold them (`Indexed::keys`, all of its names' last parts for `name`) inside the plan's ranges (`Plan::holds`, the same inclusive byte comparison `run_plan`'s index reads make);
  - then the whole query matched for each name, as `query` does.
  - So a file whose attribute matches but is of another type than its index (an INT64 `rating` against an INT32 index) is found by neither; a file with no number is in no index and found by neither.
  - None for no file: gone, a directory, a name past a symbolic link.
- **The live query** (`Live::update`, `worked_out`): each change that concerns it is applied to the answer so far.
  - Made or changed (a file under the directory): asked about alone; each of its names set in or out, so a change through one hard link tells of the other names in the directory too.
  - Removed: it and everything under it leave.
  - Renamed: what was under the old path leaves; the new path is asked about - a file alone, a directory moved in as a query of its own (`matches` on it), its answer put under its path.
  - Asked again whole, as before: Replaced (a roll back), Overflowed, a change to the directory itself or one above it (which ends the query if the directory is gone), and a store that cannot say of one file (NotSupported: every store but TaajFS; `Mounts` passes it to the store the directory is on).
  - The events are as before: LEFT for what was and is not, then ENTERED for what is and was not, each in order - only the work changed.
- **What the client may see** (`shown`): a match worked out alone passes the same two rules `matches` applies to a whole answer - not a file waiting in REMOVED, and what the user's view shows.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where a directory names its attributes | The first block's last 8 bytes, which no layout wrote | A slot of its own: one name fewer in every block, and a slot the parser would have to skip. The header: its 56 bytes are all used |
| Their block | The file's own "JAA8" | A layout of its own: a second parser and checker for the same values |
| How rewrites keep them | In `DirMeta`, with the metadata | A field read and written again in each rewrite: a dozen places, and the next rewrite added would drop them |
| A damaged directory attribute block | `Kind::Directory`: repair drops the attributes, keeps the names | `Kind::Damaged`, as a file's: repair would remove the directory and all under it |
| Indexes | Not for directories | Numbering directories: a number kept in the directory, and the names map kept true for it through every rename, removal and snapshot |
| Version | 23, raised only by a directory's first attribute | A feature bit: older code must be kept away entirely, and the version number is what does that |
| A list past one block | A first block naming up to 16 more, the bytes going on in them | A chain (each block naming the next): a read waits on each block in turn, and one bad block loses all after it. A file's index of data blocks: a whole inode's machinery for 64 KiB |
| Its limit | 65535 per value (the 16-bit length), 69424 in all | Longer values: a new head layout; 64 KiB is XFS's and Linux's limit |
| Names | Still one block's room in all | Names past it too: ATTRS's answer, one message, would no longer hold them |
| A list one block holds | Still JAA8, the volume not raised | Always JAA9: every volume raised at its first attribute, for nothing |
| The protocol | 8 KiB per value, always fits a message | Values in pieces (offset and length, as READ has): a protocol change of its own (Not done) |
| Quota | Every block of the list | One block, as before: 16 blocks a file no quota sees |
| One file's answer (J113) | QUERY's own: its keys in the plan's ranges, then the query | The query's terms alone: a file of another type than its index would be found live and not by QUERY |
| A directory moved in | A query of that directory | Each file under it asked alone: as many lookups as it has files |
| What cannot be worked out | Asked again whole, as before | Ending the live query: a roll back would end every one |

## Bugs

Part 1: none found in the code. One test was wrong at first, and taught something about version 22.

- **Evidence.** `a_damaged_directory_attribute_block_is_found_and_repair_drops_only_it`: the check found nothing wrong after the attribute block was damaged on the device. A `DEBUG` line in the walker showed the committed tree's `d` naming no attribute block.
- **Cause.** Not a bug: version 22's commit records (j115-3). The commit that wrote the attribute block lists it in its record. A block it lists that is not what it says makes that commit one a power cut tore, so the slot before it is mounted, and that slot has no attributes to be damaged. The test damaged a block of the newest commit.
- **Fix.** The test makes one more commit before it damages the block, as a disk going bad later would. The comment in the test says why.
- **Proof.** The test passes; the record's rule is the one entry j115-3 wants.

Part 2: none in the code; two in the tests and their tools.

- **A stale test binary after a hand mutation.**
  - **Evidence.** After the part-2 mutation runs, the two tests of the raise to 24 failed with the volume still at 10 (`left: 10, right: 24`) - although under the eighth mutation (the raise taken out) exactly that is expected, and the source was back. A `DEBUG` line added to `raise_version` showed it raising to 24, and the test then passed that line.
  - **Cause.** The mutation script kept the source with `shutil.copy` (a new modification time, taken before the mutated file was written) and put it back with `move`. The restored file was older than the build of the mutant, so cargo saw nothing to rebuild and ran the mutant's binary.
  - **Fix.** A mutation script from now on writes the real source back as a new write, newer than the mutant's build. Every file was touched before the full runs below.
  - **Proof.** The part-2 mutation results stand: each mutant was written after the build before it, so each was built. The runs after them are the full runs below, on touched sources.
- **A free count that counted a layout change.** `values_past_one_block_round_trip...` counted the blocks a list takes from a count taken at version 10; the first big list raised the volume to 24, whose free map has the two levels of version 17 - a block more. The test now counts from after the raise, and says why.

Part 3: one gap, older than this branch, found by the new random test.

- **Evidence.** `a_live_querys_answer_worked_out_is_always_what_a_query_says`, on `d`: at step 261 a change to `other/c` - a hard link of `d/a` made earlier - left `d/a` out of the live answer while QUERY found it.
- **Cause.** A change outside the directory does not concern a live query on it (`concerns`). A hard link (J109) can have a name inside and one outside; a change through the outside name changes the inside one's match. Asking the whole query again had the same gap: it was never asked.
- **Not fixed here.** Seeing it means asking about every change anywhere on the volume, for every live query; with a file's own fields indexed every regular file is numbered, so no cheap test tells which files have names elsewhere. The random test makes hard links only on the root's query (where every name is inside), and this is under Not done.

Part 4: found when live-links-1 was refreshed onto main (2026-12-26), in its first boot64-test - this branch ran no boot.

- **Evidence.** `boot64-test` failed on `^library: [0-9]+ checks, all passed`: `clib: FAILED: a value past XATTR_SIZE_MAX: E2BIG`, `clib: FAILED: more than a file's attributes hold: ENOSPC`, `clib: FAILED: removexattr, fremovexattr` (library: 3 of 722 checks failed).
- **Cause.** Part 2 raised `XATTR_SIZE_MAX` from 4079 to 8192 and the room of a file's attributes from one block to 69424 bytes, but clib's `attributes()` still sent 5000 bytes expecting E2BIG and 4070 expecting ENOSPC: both were taken. The third followed: `user.big` was left, so the list was not empty after the removals.
- **Fix** (`libc/programs/clib.c`, on live-links-1-r). E2BIG for `XATTR_SIZE_MAX + 1` bytes; ENOSPC checked by giving values of `XATTR_SIZE_MAX` until one is refused (the ninth, at 69424; 8 to 11 given accepted, so the check does not hang on the exact count), each then taken away again (a check of its own).
- **Proof.** `boot64-test` passed with it: `library: 723 checks, all passed`.

## Tests

### Part 1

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

### Part 2 and part 3

The same caps. On the branch with both parts, every file touched first (Bugs, part 2):

- **`cd taajfs && cargo test`: 430 tests of the library, 24 + 22 + 8 of `tests/`, all passed.** The new tests:
  - `format.rs`: a big list round-trips at each boundary - 4080 bytes (one more block), 7975 and 7976 (the first more block full, and one byte past: two), 65535 (sixteen), several values with one straddling the first block's end, and all 69424 bytes of room; a byte more, or sixteen names of 255 bytes, does not fit; its more blocks swapped do not read as the list. A damaged big list is refused: a block short, a count of more blocks its length does not need, past sixteen, a length one block holds, a length an attribute runs past, a pointer to no block, a count of attributes not there; a JAA9 is never read as one block.
  - `volume.rs`, "values past one block": the same boundaries through the volume - its version stays 10 at 4079 bytes and is 24 at 4080, the blocks each list takes, the old list's blocks given back at each change, a remount and a clean check; refused and nothing written past the room, past 65535, and for names past one block; every block back when the list goes and with the file.
  - a directory and the root with big values, through 300 names (hashed), a snapshot (its clone sees the old value), a change and a rename;
  - a volume of 23 reads and stays 23 until a list needs more than one block;
  - a power cut at every write of a big value set on a file and then on a directory, with records (version 22): the old list or the new, each read whole, the free map as walked, more than 20 cut points;
  - a damaged block after the first, of a directory's list and of a file's: `attributes` says Checksum of that block, the check names that block for each, repair drops the directory's attributes and keeps its names;
  - copies: every block of both lists has its copy; a scrub mends a damaged block after the first and a damaged first (mended 2, lost 0); damaged again, both read from their copies; a snapshot's clone sees the list before;
  - quotas: 1 block for a small list, 17 for the longest value, 2 for 5000 bytes, 2 fewer when the file goes; the check agrees at each step.
  - Changed fixture: `everything_high` gives a file a 20000-byte value and a directory a 9000-byte one, so every shrink test - with copies, and a power cut at every write of a shrink - moves big lists, and `holds_everything` reads them in the live tree and the clone.
  - Changed tests: `what_attributes_cannot_be_is_refused_and_changes_nothing` (3000 and 2000 bytes fit now: names past one block and two values past the room are refused), `attributes_that_do_not_fit_are_refused_and_the_largest_fits` (one block's limit is `ATTRIBUTE_VALUE_MAX8`).
  - Part 3: `query_file_says_of_each_file_what_query_says` - seven queries (attributes, `name`, `size`, and, or, not, a pattern) on three directories, a hard link, a symbolic link, and an INT64 `rating` that matches `rating > 3` but is in no INT32 index: for every file and each of its names, `query_file` says what `query` says, and together they say all of it.
- **`cd fileserver && cargo test`: 246 + 3 tests, all passed.**
  - `attributes_work` (both stores): eight values of `ATTRIBUTE_SENT_MAX` bytes written through the protocol, read back, and a ninth refused (TooBig) - the list's room.
  - `a_live_querys_difference_is_worked_out_from_the_changes_without_asking_again_whole`: a store that counts its queries - values in and out of range, a file made, renamed in the directory, moved in and out, removed: one query in all (the first), six files asked about; a hard link's other name told of; a directory moved in asked as one query, moved out with what was under it.
  - `a_live_querys_answer_worked_out_is_always_what_a_query_says`: 600 random changes (values, files made, removed, renamed in and out, hard links, directories moved in and out, made and removed) on `d` and on the root: after each, the live answer is what QUERY says, and the events are exactly the difference (251 and 286 changes made, 31 and 62 of them telling something).
  - The three live query tests before this branch pass unchanged: the events are the same.
- **`cd tools/tfstool-rs && cargo test`: 19 + 13 tests, all passed**; the test of part 1 now also writes a 20000-byte value with `setattr`, which `fsck` passes and the volume reads back at version 24.
- **Hand mutations**, each caught (the tests filtered; a mutant that hung was stopped by hand):

  | Mutation | Caught by |
  |---|---|
  | P1: `attribute_blocks` leaves out the blocks after the first | 9 tests failed (the walk is not the map kept up to date; the quotas) |
  | P2: a shrink moves a big list's first block alone | the shrink tests: the power-cut shrink test looped, every shrink refused, and was stopped |
  | P3: the upgrade to copies leaves the blocks after the first uncopied | 2 tests failed |
  | P4: the scrub does not visit the blocks after the first | `a_big_lists_blocks_all_get_copies_and_are_scrubbed` (mended 1, not 2) |
  | P5: the check reads the blocks after the first without marking them | 7 tests failed (their blocks marked used and reached by nothing) |
  | P6: a big list charged as one block | `a_big_list_is_charged_every_block_and_the_check_agrees` |
  | P7: the list's bytes in the first block cut a byte short | 8 tests failed, the format's round trip first |
  | P8: the volume not raised to 24 for a big list | 6 tests failed (the shrink tests, the power cut, the quotas), and the two tests of the version |
  | Q1: `Plan::holds` always true | `query_file_says_of_each_file_what_query_says` (the INT64 `rating`) |
  | Q2: a file's other names not set | both new live tests |
  | Q3: a removed directory's matches under it kept | both new live tests |
  | Q4: a directory moved in not asked about | both new live tests |
- `cargo clippy --all-targets` of taajfs, fileserver and tfstool: none on a line this branch added (checked by line against the diff), but tfstool's test's unused `run` results, as every test there has them; two in the new tests were fixed.
- `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins` and `cd libc && RUSTC_BOOTSTRAP=1 cargo check --release` (x86_64): no warnings or errors.
- `python3 tools/journal-check.py`, `python3 tools/lanes-check.py`: passed.

## Not done

- **Directories in indexes and queries** (above).
- **Values past 8 KiB through the file protocol**: ATTR_READ and ATTR_WRITE carry a value in one message. Reading and writing a value in pieces (an offset and a length, as READ has) is a protocol change of its own. `tfstool` reads and writes all 64 KiB on the host.
- **A live query and a hard link with a name outside its directory** (Bugs, part 3). Done since in live-links-1 (the next entry).
- **A move told as a move** (J113's other part left): a rename is still a LEFT and an ENTERED. Done since in live-links-1: MOVED, asked for by LIVE_MOVES.
- `attrs64-test` checks `attr set docs a b` and `attr docs` on TheTaaJ and `tfstool attrs` of `docs` after, but it was not run here: it waits for the night test.

## Testing note

- On the host: `tfstool setattr IMAGE docs window 10,10`, `tfstool attrs IMAGE docs`; `tfstool dump IMAGE` shows `attributes in N` on the directory's first block; `tfstool fsck IMAGE` checks it.
- On TheTaaJ: `attr set docs window 10,10`, `attr docs`, `attr rm docs window`; `attr set / volume home` for the root's.
- Long values on the host: `tfstool setattr IMAGE FILE long "$(head -c 20000 /dev/zero | tr '\0' x)"`, then `tfstool attrs IMAGE FILE` and `tfstool fsck IMAGE`; `tfstool dump IMAGE` says version 24.
- Live queries: `query -l 'rating > 3'` in a directory of rated files on TheTaaJ, then `attr set` a rating in and out of range in another shell - each change says ENTERED or LEFT at once, as before; with many matching files it no longer reads them all again after each change.
- Automated: `cd taajfs && cargo test` (the volume's and the check's tests); `cd fileserver && cargo test attribute live`; `make attrs64-test` (in `make test64`) types `attr set docs a b` and `attr docs`; `make live64-test` runs `livecheck` on TheTaaJ (both CPUs): files entering and leaving as values change and files are renamed, moved and removed.
