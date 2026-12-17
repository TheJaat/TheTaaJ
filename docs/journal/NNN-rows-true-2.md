# Tonight's items' rows made true: J116 and J117 done, J115's and K235's steps noted (rows-true-2)

*Journal entry #NNN · TheJat-WSL, the night of 2026-12-16 to 17. On `j117-batch-1`, the top of the night's stack. Like `rows-true-1`: the work list says what is built.*

## What changed

- **J116 done** (docs/items/era-14.md). Its row asks for "two copies of the metadata, a bad block read from the other and written again":
  - `copies-1` (entry 473) gave the copies and the reads;
  - `copies-2` (entry 480) gave the scrub;
  - `j116-mend-1` gave the write when a bad block is read.

  The two ideas j116-mend-1 left for later go in its Notes: copies of chosen files' data, and a scrub on a schedule.
- **J117 done.** TRIM, quotas per owner and compression per file (`trim-1`, entry 475); DISCARD in the drivers (`blk-discard-1`, entry 476); freed blocks told safely (`trim-2`, entry 477); the file protocol's TRIM and quotas, with `fstrim` and `quota` (`fstools-1`, entry 481); discards batched (`j117-batch-1`). What goes further is listed in its Notes: group quotas and grace periods, zstd, compressing an existing file on request, and AHCI in the TRIM boot test.
- **docs/lanes.md:** J116 and J117 out of `taajfs`'s table, as lanes-check requires for done items.
- **J115** stays open (TheTaaJ is still well behind ext4). Its Notes gain its steps since entry 492 (j115-1 to j115-5, j117-batch-1) and what is left: the disk's write request, and the commit's own work.
- **K235's** Notes gain the steps built by TheJat-WSL (browse-1 to browse-3, k235-1, https-roots-1, browse-gzip-1). The item stays in `desktop`'s table, where it is: moving it between lanes is for MaK-WSL and the user.

## Testing note

- `python3 tools/lanes-check.py`: "142 open items; 132 rows in 14 lanes; 22 named as not in a lane", and "every open item is in one lane".
- Each entry cited was checked against its journal's title.
