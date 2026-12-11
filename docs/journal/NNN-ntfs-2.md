# NTFS written: files changed, grown, cut, made and removed (ntfs-2)

*Journal entry #NNN · ntfs-2, written on TheJat-WSL, 2026-12-11. ntfs-1 read NTFS; this writes the part of it that Linux's ntfs3 and ntfs-3g agree on. Based on `fat-short-1` (TheTaaJ 8c7646f7, which has ntfs-1); TheKernel `fcac0dc`, unchanged.*

## Why

The disks and sticks people carry from Windows are NTFS. ntfs-1 let TheTaaJ read them; a file could not be saved back. This branch writes them, but only as far as can be done without NTFS's log and without rebalancing its B+ trees: changing a file, making it longer or shorter, and making and removing files in a directory that is there.

## What it is

**`Device`** gains `write` and `flush`, with defaults that refuse and do nothing, so a read-only device stays as it was.

**`ntfs/src/write.rs`: a file's bytes.**
- **Records written back:**
  - a new update sequence number, each 512-byte stride's last two bytes saved in its array;
  - written at their place in $MFT, and in $MFTMirr too for the records it mirrors.
- **In place:**
  - a resident file's value is changed in its record;
  - a non-resident file is written through its runs;
  - a write past the initialized size first writes zeros up to it, then moves the initialized size.
- **Grown:**
  - a resident value grows in its record while it fits;
  - when it no longer fits, it becomes non-resident: clusters are found and marked in $Bitmap, the old value is written there, and the attribute is rewritten with its run list;
  - a non-resident file gets more clusters, from the end of its last run if they are free (the run then just grows);
  - new clusters are not zeroed: the initialized size stays, and what is past it reads as zeros.
- **Cut:**
  - runs are trimmed, and the clusters past the new end are freed;
  - a file cut to nothing becomes resident (empty) again, with all its clusters freed.
- **Each name's index entry** in its directory gets the file's sizes and times. Windows lists a directory from these copies, and stale ones are what chkdsk calls "minor inconsistencies".
- **Times:** with a clock, the modified and changed times in $STANDARD_INFORMATION.

**`ntfs/src/create.rs`: files made and removed** in a directory that is there.
- **Made:**
  - a free record from $MFT's own bitmap (from record 24 on, as Windows leaves 16-23), its old sequence number taken over;
  - the record built: $STANDARD_INFORMATION (the directory's, with its security id, the times now, ARCHIVE), $FILE_NAME (POSIX namespace, as ntfs-3g names what it makes), and an empty resident $DATA;
  - its index entry put in collation order: by $UpCase, then as written, in the index root or the leaf block it falls in;
  - a name that is there in any case is Exists, and a name Windows cannot have is refused.
- **Removed:**
  - its index entries (a long name and its DOS one, if both) taken out;
  - the record marked not in use, its sequence number moved on so old references are seen to be stale;
  - its clusters and record freed in the two bitmaps.

**Refused per file, nothing written** (`Error::NotWritten`, the protocol's NotSupported):
- compressed, sparse and encrypted files, links and reparse points;
- a file whose attributes are in more than one record (an attribute list);
- the system's files;
- a run list that would no longer fit in the record;
- an index that would have to split (no room in the node);
- a name in an index node that leads down, or a block that removal would leave empty (rebalancing);
- directories made, removed or renamed, and renames;
- $MFT growing: with no free record, a new file is Full.

**The volume:** written only when clean. One marked dirty is read and not written (`read_only_because`), and one whose log is not empty is not mounted at all (from ntfs-1).

**NtfsStore** writes, makes (a write or `touch` of a name not there), cuts and removes. What the crate does not write is NotSupported. Modes, owners and times are taken and kept nowhere, as on FAT. Stamps only grow, kept by record (so hard links share one). Changes are flushed at once, or at the end of a held group. **mnt** mounts NTFS read-write, and says why when it doesn't: a read-only disk, or a volume marked dirty.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The log | No log records written; only a volume whose log is empty or clean is written, and the log is left as it is, so Windows and ntfs-3g mount it after with nothing to replay | Writing $LogFile records (Windows' own format, restart areas and LSNs: another branch's work, and a wrong record is worse than none, since Windows would replay it over the volume) |
| What stands in for it | The order of the writes, as ntfs-3g does (it keeps no log and sets no flag while it writes): see below | $Volume's dirty flag set before the first change and cleared at flush (Bug 2: $Volume is mirrored, and a cut between its two copies leaves a volume ntfs-3g refuses to mount) |
| The order | Grow: clusters marked, flush, record. Cut: record, flush, clusters freed. Make: record marked in $MFT's bitmap, record, name in the index. Remove: name out, record not in use, bitmaps. Index entries' copies of sizes last | Any order that can leave a record pointing at clusters marked free (another file would take them) |
| A dirty volume | Read only, and said why | Written (it was cut off, or chkdsk is wanted: only a checker can say it is whole) |
| Index changes | Into a node with room; otherwise refused | Splitting and merging nodes (the B+ tree's rebalancing, with its own cut-safety order: a later branch) |
| A new file's namespace | POSIX, as ntfs-3g | Win32 plus a DOS 8.3 name (Windows makes these on system volumes; ntfs-3g does not, and Windows reads POSIX names) |
| A new file's security | The directory's security id | A descriptor of its own in $Secure (writing $Secure's indexes: far past this branch) |
| Clusters for a growing file | Just after its last run if free, else the first free from there on | Anywhere first-fit (more fragments: each one a run the record must hold) |
| Testing what was written | ntfs-3g (FUSE, mounted read-only) reads every file; `ntfsfix -n`; ntfsinfo's free clusters against the sizes; ntfs-3g then writes on the same volume and the crate reads what it wrote | Comparing with the crate itself only (it would agree with its own mistakes) |

**The window a cut can still hurt.** A record is 1 KiB, two sectors, and a disk writes one sector at a time. A cut between the two leaves the record torn: its update sequence shows it, and ntfs-3g and this crate refuse that one file until chkdsk mends it. The same is true of an index block (4 KiB, eight sectors). Without a log no writer can close this window, and ntfs-3g has it too. The cut tests cut between whole writes, not inside one.

## Bugs

1. **The test's model forgot a hard link:** `dir/hard link` is `small.txt`, so a write to one is a write to both. The crate was right.
2. **The dirty flag made a cut fatal.** The first design set $Volume's dirty flag before writing and cleared it at flush. The cut test showed that a cut between the $MFT and $MFTMirr copies of $Volume's record leaves them different, and ntfs-3g then refuses to mount ("$MFTMirr does not match $MFT (record 3)"). ntfs-3g itself sets no flag while it writes (checked: $Volume's flags stay 0 while it is mounted read-write). Fix: no flag; the order of the writes alone, as above.
3. **A panic on a cut device.** After a cut the device took no more writes, so a file grown out of its record was still resident when read back, and the write indexed past its value. Fix: the resident write checks its bounds (Corrupt, never a panic).
4. **In the tests, `fusermount -u` failed now and then** just after a mount or a write ("busy"). Fix: retried, up to 5 seconds.
5. **Stamps went backwards without a clock.** NtfsStore's first stamp for a changed file was 1, below the one its time on the volume gave it, so a change looked older. Fix: a new stamp is past the file's old one too.
6. **The boot's `write /mnt/made.txt` said "no such file"**, though every host test made files (mnt64-test's first run). The client's `write` sends TRUNCATE before it writes, and the Store contract is that TRUNCATE makes a file that is not there. NtfsStore's `truncate` looked the file up and stopped at NotFound. Fix: `truncate` makes it, as `write` does. Proof: the store test cuts a file that is not there, and the second boot.
7. **WRITE answered the bytes written, not the file's size after**, which is what the contract and every other store answer. Found while reading the contract for Bug 6. Fix, with the store test asking for 20 after writing 5 bytes over a file of 20.
8. **In the boot test, ntfsfix said "the alternate boot sector... BAD"** (mnt64-test's second run, every check in the machine passed). The test took the volume out of the disk from its first sector to the disk's end, a megabyte past the volume, and ntfsfix looks for NTFS's copy of its boot sector in the image's last sector. Fix: exactly the partition's sectors. The disk of that run, taken out so, passed ntfsfix -n and read right in ntfs-3g.

## How I checked it

- `cd ntfs && cargo test`: all pass, 4 write tests new (`tests/writes.rs`), on volumes mkntfs makes and ntfs-3g fills.
  - `what_ours_writes_ntfs_3g_reads`, with 4 KiB and 512-byte clusters:
    - changes: in place, resident and not; grown in its record; moved out of it with a gap of zeros; grown with a write past the initialized end; cut; cut to nothing;
    - then ntfs-3g reads all 9 files byte for byte, `ntfsfix -n` passes, and ntfsinfo's free clusters moved by exactly what the sizes say.
  - `files_ours_makes_and_removes_ntfs_3g_sees`:
    - 7 files made: in a directory whose index is its root only, in the root's (with blocks), and in one of 400 names; two past ASCII; in an order that is not the index's;
    - Exists for a name in other letters, Name for `a:b`;
    - 3 removed, one from each kind of index; a hard link and a directory refused;
    - ntfs-3g lists each directory as expected (so the index is in order: its readdir walks it), reads the files, and `ntfsfix -n` passes; $Bitmap moved by +2 and -13 clusters as it should;
    - then ntfs-3g writes 30 files of its own and rewrites one of ours, and the crate reads all of it, so ours' records and clusters were marked used.
  - `a_cut_at_any_write_leaves_a_volume_ntfs_3g_mounts`: 6 operations (grow, out of the record, cut, cut to nothing, make, remove), each cut after every one of its writes. Every result mounts in ntfs-3g and reads all 9 files, passes `ntfsfix -n`, and mounts writable in the crate.
  - `what_is_not_written_is_refused_and_nothing_changes`: sparse and compressed files, a directory, a system file. Nothing is written. A volume marked dirty, in both $Volume copies, is read-only.
- `cd fileserver && cargo test`: 122 passed; `files_are_written_made_cut_and_removed` covers NtfsStore's writes, appends, make, touch, cut, remove, the NotSupported cases, a held group, and a remount.
- `tools/coverage.py`: ntfs 91.7% (floor 90), fileserver 88.4% (floor 88).
- `make mnt64-test` and `aarch64-mnt-test`: the NTFS boot now writes. `write /mnt/made.txt ...`, `cat` it, a file made and removed, and `mkdir` refused. Then on the host, the partition taken out of the disk: `ntfsfix -n` finds it whole, and ntfs-3g reads made.txt, not gone.txt, hello.txt as it was, and many/'s 2000 names.
- Boots, one at a time under the lock, all passed: mnt64 (its third run; Bugs 6 and 8 the first two), aarch64-mnt (the same NTFS step on AArch64, ntfsfix and ntfs-3g after), boot64 and aarch64. The second run's disk, taken out right by hand, also passed ntfsfix -n and read right in ntfs-3g.

## Not done

- **Index splits and rebalancing:** a full node refuses a new name; a name in an inner node, or the last in a block, refuses removal.
- **Directories** made or removed, and **renames**.
- **$MFT growing:** with no free record, a new file is Full.
- **Attribute lists**, compressed, sparse and encrypted files, alternate data streams, reparse points: refused per file.
- **$LogFile records:** none are written, and a cut inside one record's write leaves that record torn (see Design decisions).
- **DOS 8.3 names** for new files, and security descriptors of their own.
- **The directory's own times** are not moved when a name is added or removed.

## Testing note

- `cd ntfs && cargo test` and `cd fileserver && cargo test`: need mkntfs, ntfs-3g, ntfsinfo, ntfsfix and FUSE (`/dev/fuse`, no root); without them each test says so and passes.
- `make mnt64-test` (and `aarch64-mnt-test`): the NTFS step now writes, and checks the disk with ntfsfix and ntfs-3g afterwards.
