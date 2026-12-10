# Long names on other systems' volumes (longnames-stores-1)

*Journal entry #NNN · longnames-stores-1, written on TheJat-WSL, 2026-12-10. J118's names on J119's volumes, in the `files` lane; ntfs-1 with names255-2 merged in (in TheTaaJ and in TheKernel: the kernel at `b0de56a`, names255-2's `3446f21` with spawn-1's `870cad6` merged, and this branch's `mnt-test.sh`).*

## Why

names255-2 made the file protocol's version 2: names of 255 bytes, paths of 4095. The stores of other systems' volumes - FAT, exFAT, ext4, NTFS - each said in its entry that a name past 64 bytes "is listed but cannot be opened": the protocol's old limit, not theirs. Those systems hold names of 255 (bytes for ext4, UTF-16 units for the others). With version 2 they can be opened, made, moved and removed.

## What it is

- **The merge.** names255-2 into ntfs-1, in TheTaaJ and in TheKernel. The only conflict was the kernel's pointer, and the kernel's own merge was clean. `idl-check` passes.
- **What was limited at 64.** Nothing in the stores or the crates under them: FAT's `LONG_MAX`, exFAT's and ext4's `NAME_MAX` and NTFS's check were 255 already. The limit was the protocol's `COMPONENT_MAX`, which names255-2 raised. What 255 needed was what follows.
- **`NameTooLong`**, the file protocol's status 25 (libc's ENAMETOOLONG, "the name is too long").
  - A name of 255 UTF-16 units - a FAT, exFAT or NTFS name - is up to 765 bytes of UTF-8: no request can carry it.
  - `answer_request` checks every request once: a name in its path past 255 bytes, or a RENAME's or LINK's new name. It answers NameTooLong where it was BadName.
  - names255-2's tests of 256 bytes now expect it. The IDL's comment says 0 to 25, and its generated files and docs were made again.
- **Listings leave out a name past 255 bytes** (FatStore, ExFatStore, NtfsStore). A listing's entry keeps a name's length in one byte: such a name would have been sent with its length wrapped. It is left out before `from` counts, so the entries' numbering holds. (ext4's names are 255 bytes at most.)
- **FAT: a free run before a directory's end was not found** (Bug 1).
- **exFAT: a set longer than a sector**, which a name past 210 units needs (19 entries for 255; exfat-3's Not done):
  - **made in two writes**: its secondary entries, its file entry not yet in use, then the file entry alone (one entry, one sector). Cut between, what is there is secondary entries with no file entry: the set is there whole, or not at all.
  - **deleted the other way round**: its file entry first, alone, then the rest.
  - **rewritten** (sizes, times) by its first two entries only, the only ones that change. A long set is placed so that those two share a sector.
  - **the reader passes over** secondary entries with no file entry before them, where it refused the directory. fsck.exfat says "unknown entry type 0xc0 / 0xc1" and offers to delete them. exfat-check accepts that finding in a cut volume, as it accepts clusters past an end.
  - A short set (up to 16 entries) is written as before, in one sector.
- **Tests**:
  - **FAT** (`volume.rs`): names of 64, 65, 200 and 255 units, and of 255 é (510 bytes), made, listed, read, found in other letters (ASCII), moved into a directory under another long name, removed. 256 units are refused, and the volume holds nothing after.
  - **exFAT** (`write_tests.rs`): the same, each set's length checked (2 + 1 per 15 units), its first two entries in one sector.
    - The random runs pick names of 255 units, ASCII and é, among their others.
    - A new cut test makes, moves across directories, writes to and removes names of 255 units (sets of 19), cut after each of its writes (27 cut volumes, from none written to all). Every finished file reads back, every set is whole or gone, every cut volume is clean or mended by `fsck.exfat -y`.
  - **The stores** (`fileserver/src/long_names.rs`), through `serve`:
    - FAT and exFAT: names of 64, 65, 200 and 255 bytes and 85 euro signs (255 bytes) are written, listed, read, moved and removed. 255 é is NameTooLong in a WRITE and a RENAME, and a file of that name, made on the volume itself, is left out of the listing.
    - ext4 (made by mkfs.ext4 -d) and NTFS (made by mkntfs, filled by ntfs-3g): the same names are listed, read and stat'ed, and 256 bytes is NameTooLong.
  - **`make fatcheck`**:
    - mtools puts a name of 255 units on each FAT volume for ours to read (the tree compared whole);
    - ours puts 255 m and 255 é, which mtools reads back byte for byte;
    - exfat-check holds the long-name cuts to fsck.exfat.
  - **`make ext4check`, `make ntfscheck`**: their trees gain a name of 255 bytes, one of 85 euro signs, and a directory of 200 with one of 255 in it - listed and compared byte for byte.
  - **The mnt boot steps**, with names of 100 bytes typed whole (Bug 5: the shell's wildcards do not reach into a mount; 255 letters typed would outlast a boot - 255 is the host tests', and names255-2's longnames64-test's on TheTaaJ's own disk):
    - FAT (`kernel64/scripts/mnt-test.sh`, TheKernel) and exFAT: `cat` a file of 100 p's, `cp` it into `made`, `mv` the copy to 100 q's, `rm` a file of 100 k's. On the host, mtools or fattool find the renamed copy with the bytes written, the p's still there, the k's gone, and fsck clean.
    - ext4 and NTFS: `cat` a file of 100 p's.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A name past 255 bytes | NameTooLong, a status of its own | BadName, as names255-2 left it: C's programs tell ENAMETOOLONG from EINVAL, and "not a valid name" is wrong for a name that is valid but long |
| Where it is checked | Once, in `answer_request`, for every store | In each store: four places to forget, and TaajFS's too |
| A listed name past 255 bytes | Left out of the listing | Sent: its length does not fit the entry's byte; cut: two names could become one, and the cut one opens nothing |
| exFAT's long sets | Secondaries first, the file entry last, alone; deleted file entry first | Written whole after the directory's end marker, the marker then turned to "unused": a long set is still deleted in two writes, so the reader must pass over lone secondaries anyway, and one rule serves both |
| A rewrite | The first two entries only | The whole set: a long one across sectors can be cut in two, its checksum then failing, for a change that touches two entries |

## Bugs

1. **FAT: a set that fits in the deleted slots before a directory's end and the free ones after it was not found, and its count underflowed** ("attempt to subtract with overflow" in `free_slots`). Found by the first test of a 255-unit name, which needs 21 slots.
   - At the end marker the search asked whether the slots after it held the whole set, forgetting the deleted run just before.
   - When the two together held it exactly, it went on to grow the directory by `count - run`, with `run` past `count`.
   - A short name rarely meets it; a long one did at once.
   - Fix: the run before the end counts. Proof: `long_names_of_64_to_255_units_are_made_read_moved_and_removed`, on FAT12, 16 and 32.
2. **A listed name past 255 bytes would have been sent with its length wrapped** (the byte a listing's entry keeps it in). Found in review: names255-2's LIST writes `name.len() as u8`, and only these stores can have such names. Fix: left out (above). Proof: the FAT and exFAT store tests list a directory holding one.
3. **exFAT: a set of more than 16 entries cut in two by a crash** (exfat-3's Not done). With 255-byte names it is real. Fix: the two-write order above. Proof: the long-name cut test. 6 of its 27 cut volumes hold lone secondaries, which fsck.exfat deletes; none has a set whose checksum fails.
5. **In the boot test: the shell's wildcards do not reach into a mount.** The first run typed `cat /mnt/p*`, and cat was told of `/mnt/p*` as it was: no file. `ls /mnt` had listed both long names, so the volume and the store were right. The shell lists a wildcard's directories through its own channel to the system disk (`files.look`), which has no /mnt mount, and finds nothing there to match. Fix, for this test: the names typed whole, of 100 bytes. The shell's wildcards are in Not done.
4. **In the tests: FAT compares names without case for ASCII only** (its crate's choice since entry 248), so "É" does not find "é" there. The test uses capitals of ASCII names.

## How I checked it

- `cd fat && cargo test`: 44 passed, 3 of them new (FAT's long names; exFAT's long names and their cut test).
- `cd fileserver && cargo test`: 114 passed, 4 of them new (`long_names`); names255-2's tests of 256 bytes expect NameTooLong.
- `make fatcheck`: `fat-check: 40 checks, mtools and fsck.fat agree`; `exfat-check: 261 checks, fsck.exfat and dump.exfat agree (... 5 written; 87 cut off, 19 of them mended by fsck.exfat -y)`.
- `make ext4check`: 21279 checks. `make ntfscheck`: 6120 checks.
- `make idl-check`: passes.
- `make mnt64-test`: passed on its second run (Bug 5 the first). FAT's two boots, exFAT's written one, ext4's and NTFS's each read the file of a 100-byte name; on FAT and exFAT one was made, renamed and removed, and mtools and fattool found it so.
- `make aarch64-mnt-test`: passed, the same on AArch64.
- `make longnames64-test`: passed - names255-2's own, unchanged by NameTooLong (clong's 256 bytes are refused by libc before a request).
- touched-parts' others, one at a time under the lock, all passed: boot64, aarch64, ahci64, nvme64, ab64, usb64, aarch64-pci, aarch64-noncoherent, aarch64-its, discard64, trimdisk64, pipe64, aarch64-pipe, query64 and live64 (most of them names255-2's merge's: trim, discard, query, live).
- `tools/lanes-check.py`: OK.

## Not done

- **The shell's wildcards do not reach into a mount** (Bug 5): `cat /mnt/p*` matches nothing. The shell lists through `files.look`, not its namespace with its mounts. Not this branch's (the shell's).

- **FAT compares names without case for ASCII only**; exFAT and NTFS use their volumes' up-case tables.
- **A name past 255 bytes on a volume** (a FAT, exFAT or NTFS name of more than 85 three-byte characters, say) is left out of listings: it cannot be named through the protocol at all.
- **A set another system placed across sectors** can still be cut in two by a rewrite of its first two entries, if it puts those two in different sectors.

## Testing note

- `cd fileserver && cargo test long_names`: "4 passed".
- `cd fat && cargo test cut_off`: "2 passed".
- `make mnt64-test`: each kind's step ends as before; the FAT, exFAT, ext4 and NTFS boots also read `kept for the host` from a name of 255 bytes, and the FAT and exFAT ones make, rename and remove one, which mtools and fattool find on the host.
