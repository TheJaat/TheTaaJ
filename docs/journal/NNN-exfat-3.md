# exFAT written (exfat-3)

*Journal entry #NNN · exfat-3, written on TheJat-WSL, 2026-12-10. J119's third step, in the `files` lane; stacked on exfat-2 (whose entry, and exfat-1's, come with it until they are merged).*

## Why

exfat-2 served exFAT at `/mnt`, read only. A stick is for carrying files both ways, and most sticks are exFAT. This step writes it: the `fat` crate's exFAT side, then `ExFatStore` and `mnt`.

exFAT keeps no journal. What a power cut or a pulled stick leaves depends only on the order of the writes, so this entry writes that order down.

## What it is

**`fat/src/exfat/write.rs`**: `make_directory`, `touch`, `write`, `truncate`, `remove`, `rename`, `flush`, `set_clock` and `writable` on `ExFat`.

- **Allocation.** The bitmap is read whole at the first change and kept in memory; each change writes only the sectors of it that changed.
  - A new file goes in the first run of free clusters long enough, with no table links (NoFatChain).
  - It grows in place while the clusters after it are free.
  - When they are not, it becomes a chain (see the order below) and grows anywhere, from after its last cluster on.
  - The table is written a sector at a time, each sector once per change.
- **Entry sets.**
  - A new set gets its stream entry, its name entries, the name hash (of the name up-cased by the volume's own table) and its checksum. Names are compared through that table, so `ÀBC` finds `àbc`.
  - A file's set is rewritten with its new first cluster, flags, length, ValidDataLength and time.
  - Sets are written into unused entries, which the scan finds before the directory's end.
  - A directory with no room grows by a cluster of zeros, the root by its chain.
- **ValidDataLength.**
  - A write past the written part first writes zeros up to where it starts.
  - Growing a file by `truncate` does not move ValidDataLength: the new bytes read as zeros without being written.
  - Cutting a file lowers ValidDataLength with its length.
- **Refused means unchanged.** A create that would not fit is refused before anything is written: the room for its set and the clusters it needs are checked first. The only thing left behind is a directory grown by a cluster of zeros, which is still the same directory.
- **Not written**:
  - TexFAT's volumes with two tables;
  - a volume mounted from its backup boot region (the main one is damaged).

  Both give the new `Error::ReadOnly`, which FatStore maps too.
- **`Error::ReadOnly`** joins `fat::Error`, with "the volume is not written".

**The order of the writes**, also at the top of `write.rs`:

1. **The volume marked dirty** (VolumeDirty, boot sector byte 106) and flushed, before the first change after a mount or a flush. `flush` clears it once everything is on the disk.
   - Only the main boot sector is written. The flags are outside the boot checksum, and the backup region stays as it is.
   - A flag already set at mount is never cleared: that mount was cut off, and only a checker can say the volume is whole.
2. **Growing** goes in this order: the bitmap, then (for a directory) zeros in the new clusters, then their table links, then a file's data, and **last the entry set** with the new length and ValidDataLength.
   - The zeros come before the links because the root has no set: the link to a new root cluster is the commit, so it must point to zeros already.
   - A file in a row that must become a chain first gets its own clusters linked, ending where it ends. Then its set says "chained" at its old length. These are two whole steps, before it grows.
3. **Shrinking and removing** go the other way: the set (shorter, or deleted), then the table's end of chain, then the bitmap.
4. **Moving**:
   - Within a directory, to a name whose set fits in the old one's place inside one sector, it is one sector written: the new set, and the old set's other entries marked unused.
   - Otherwise the new name's set is written, then the old one deleted, as the FAT side does: a cut between leaves two names for one file, never none.
5. **A new set of up to 16 entries** (a name of up to 210 units) is placed inside one 512-byte sector, so its one write cannot be cut in two.
   - If that skips entries past the directory's end, they are written as unused (0x05), so the set is not lost past the end marker.
   - A longer set, or one another system placed across sectors, can still be cut in two. Its checksum then fails, and fsck reports it.

**What a cut leaves**, as fsck.exfat 1.3.2 says it. `write_tests.rs` cuts a run of 12 changes after every one of its 59 sector writes, and `exfat-check.sh` holds all 60 resulting volumes to fsck.exfat. 42 of them are clean (fsck.exfat 1.3.2 does not count clusters used by no file as an error: `-y` frees them). The rest show one of two findings:

- **"more clusters are allocated"** (16 volumes): clusters marked used right after a file in a row, or linked past a chain's length, before the set that makes them the file's.
  - `fsck.exfat -y` keeps them in the file, with its size raised to their end.
  - The added bytes read as zeros: they are past ValidDataLength.
  - For example, `in a row` went from 6000 bytes to 6144, its first 6000 bytes the same.
- **"cluster is already allocated for the other file"** (2 volumes): a move across directories cut between its two writes. `fsck.exfat -y` empties one of the two names; the other keeps the file.

No cut leaves a set naming a cluster the bitmap says is free, or bytes that were never written. The test checks this for every cut: each cluster any set holds is marked used, and none is held twice except in a cut move. Every file the model had finished, other than the one the cut change touched, reads back as it was. After each cut, `fsck.exfat -y` makes the volume clean.

**`ExFatStore`** (`fileserver/src/exfat.rs`) writes as `FatStore` does.

- APPEND, a rename over something (POSIX: what is there is removed first), stamps that only grow, and names in any case all work as there.
- Modes, owners and times are accepted and forgotten, as on FAT.
- `mount(device, write)`. It is read only, and `read_only_because` says why, when:
  - the disk is read-only;
  - the volume's dirty flag was set at mount;
  - the fat crate does not write the volume.
- `hold` and `commit_held` are the request loop's group. The commit is the flush, so between groups the volume on the disk is marked clean. A change outside a group flushes at once.

**`mnt`** mounts exFAT read-write.

- On a read-only disk, or a dirty volume, it mounts read only and says why, e.g. `[mnt] install.disk's exFAT volume is read only: it was not put away cleanly (its dirty flag is set): fsck.exfat can check it`.
- A read-only disk holding FAT is still not mounted, as before.

**Tests:**

- `write_tests.rs` has 11 tests:
  - the changes one at a time;
  - growth in place and the row-to-chain change;
  - directories growing past one cluster, and their sets each inside one sector;
  - names through the up-case table;
  - a full volume;
  - the dirty flag;
  - TexFAT refused;
  - changes to the builder's volumes (chained, scattered, half-written files);
  - four random runs of 400 changes against a model, the tree compared every 10, and every cluster counted at the end;
  - the cut-off run.
- `exfat-check.sh` adds two checks:
  - The written volumes (`written-*.img`, after the random runs) must be clean to fsck.exfat. They must hold what the model says (as `fattool exfat tree` lists them), and dump.exfat must count as free exactly the clusters the model says no file holds.
  - The 60 cut-off volumes: either clean, or only the two findings above, and clean after `-y`.
- `mnt-exfat-test.sh` now writes: see How I checked it.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The dirty flag | Set before the first change, cleared at each flush; one set at mount is never cleared, and `mnt` serves such a volume read only | Clearing it at mount (as if the cut never happened): a cut-off volume would look whole to the next system |
| When it is cleared | At the end of each group the request loop commits | At unmount only: TheTaaJ's sticks are pulled, not unmounted; between groups the flag says the truth |
| A new file's clusters | In a row (NoFatChain) while one fits, grown in place, chained when it cannot grow | Always chained: every file pays the table writes; Windows and Linux keep rows too |
| A row that must become a chain | Two whole steps: its own chain, ending at its end; then its set says "chained"; then it grows | Linking all of it, then the set: fsck.exfat follows the table of a file in a row as well, and saw clusters past its end (Bug 1) |
| A move across directories | New name first, then the old one deleted: a cut leaves two names | Old name first: a cut loses the file (its clusters used by none, freed by fsck) - the rule "at worst lost clusters" kept, the file not |
| A rename within a directory | In place, one sector, when the new set fits the old one's | Always new-then-old: the two-names window for the most common rename |
| A set's place | Inside one sector when it can be (up to 16 entries) | Anywhere: a set across two sectors can be cut in two, and its checksum then fails |
| TexFAT, a damaged main boot region | Not written (`ReadOnly`) | Written: TexFAT's second table and bitmap are another design; and the dirty flag lives in the main boot sector |
| The bitmap | Whole in memory from the first change; only changed sectors written | Read and written a sector at a time: allocation scans it whole anyway |

## Bugs

1. **fsck.exfat called a file in a row being made a chain "more clusters are allocated", truncate to 9216 bytes (cuts 26-33).** Evidence: the first run of the cut-off volumes through fsck.exfat. Cause: the table chain for the whole file, old clusters and new, was written while its set still said NoFatChain. fsck.exfat 1.3.2 follows the table for such a file too, and found it longer than its length. Fix: two whole steps (the design decision above). Proof: those cuts now show what any chain growing shows, and are clean after `-y`; the test checks every file the model finished.
2. **A move cut in two left two names on one file's clusters, also within one directory.** Evidence: the same run, cuts 49 and 51. Fix: a rename within a directory whose set fits is written in place, one sector. Across directories the window remains, as on FAT (design decision above).
3. **Found in review before the first run: a new root cluster was linked before it was zeroed.** The link is the root's commit, so a cut between would have made the old bytes of that cluster root entries. Fix: zeros before links, for every directory cluster.
4. **Found in review before the first run: a refused create changed the volume.** A write to a new file on a full volume would have made the empty file, then been refused; a `mkdir` would have taken its cluster, then found no room for its set. The Store's rule is that a refused request changes nothing. Fix: the set's room and the clusters needed are checked first. Proof: `a_full_volume_refuses_and_changes_nothing` compares the disk byte for byte.
5. **A write ending past 2^64 bytes said Full, not TooBig.** Found by `a_full_volume_and_a_read_only_disk` in the store's tests: the free-cluster check ran before the overflow check. Fix: the overflow first.
6. **Not a bug, a check made stricter: a random run in which little succeeds tests little.** The runs now assert that at least a third of their changes succeed. With seed 7, 191 of 400 do; the rest are refusals the model predicts (moves onto names that are there, removing what is not), each checked.

## How I checked it

- `cd fat && cargo test`: 41 passed, 11 of them new (`exfat::write_tests`).
- `cd fileserver && cargo test`: 96 passed, 5 of them new (written exFAT).
- `make fatcheck`: `exfat-check: 207 checks, fsck.exfat and dump.exfat agree (49 volumes of the tests', 6 of mkfs.exfat's, 5 written; 60 cut off, 18 of them mended by fsck.exfat -y)`.
- `python3 tools/coverage.py fat fileserver`: fat 95.5% (floor 93), fileserver 90.3% (floor 88).
- `make mnt64-test`: passed on its first run. The FAT boots are as before. Then exFAT:
  - `mnt-exfat: fsck.exfat finds exfatmake's volume clean`.
  - The written boot typed `write`, `mkdir`, two `cp` (one of 78,000 bytes), `mv` across directories, a rename in place and `rm` on `/mnt`. It ended with `mnt-exfat: whole: written by the machine, clean by fsck.exfat, read back as written`: fsck.exfat finds the volume clean, its dirty flag is clear, and fattool reads back every file as written (the 78,000-byte copy byte for byte).
  - The dirty boot gave `[mnt] install.disk's exFAT volume is read only: it was not put away cleanly ...`, then `mnt-exfat: dirty: read only, and said why; read, every change refused, the disk unchanged`.
- `make aarch64-mnt-test`: passed, the same three lines on AArch64.
- `make boot64-test`, `make aarch64-test`: passed (touched-parts' choice, with the two mnt tests and fatcheck).
- `tools/lanes-check.py`: OK. `tools/ready-check.py` finds only the stacked journals: this entry, exfat-1's and exfat-2's, and lanes-1's and spawn-1's from the base.

## Not done

- **A move across directories, cut between its two writes, leaves two names for one file.** fsck.exfat empties one; the other keeps the file. The other order would lose the file instead.
- **A set of more than 16 entries** (a name of more than 210 units) can be cut in two.
- **Vendor entries after a name** (benign secondaries another system wrote) are dropped when that file is renamed. If one held clusters, they are lost.
- **TexFAT and volumes with a damaged main boot region** are read only.
- **PercentInUse** (boot sector byte 112) is left as mkfs wrote it.
- **exfatprogs is still not installed on the build machines.** `make fatcheck` and `mnt-exfat-test.sh` say so and check less without it (`sudo apt install exfatprogs`).
- **ext4 and NTFS, read only**: J119's next items.

## Testing note

- `cd fat && cargo test exfat::write_tests`: "11 passed".
- `make fatcheck` (exfatprogs installed): ends with `exfat-check: 207 checks, ... 5 written; 60 cut off, 18 of them mended by fsck.exfat -y`.
- `make mnt64-test`: after the FAT boots, `mnt-exfat: whole: written by the machine, clean by fsck.exfat, read back as written`, `mnt-exfat: dirty: read only, and said why; read, every change refused, the disk unchanged`, then `mnt64-test passed`. `make aarch64-mnt-test`: the same on AArch64.
