# fat-fuzz-1 (K189 follow-up): FAT12/16/32 and exFAT fuzzed, and the panic it found

*Journal entry · TheJat-WSL, 2026-12-24. On main (0b4431645); TheKernel at main's (8fb4aad), unchanged. TheTaaJ: fuzz/src/bin/fat.rs (new), fuzz/Cargo.toml and Cargo.lock (the fat crate, with `make`), tools/fuzz.sh (its seeds), fat/src/volume.rs (`nth_cluster`, a test). No kernel, ABI, .service or .manifest change.*

## Why

A USB stick or an SD card is whatever its last writer made it: another system, a damaged card, or one made to break a reader. TheTaaJ's file service mounts FAT and exFAT volumes from removable media with the fat crate, and nothing had fuzzed that crate. K189 lists every parser of untrusted input, and this one carries the most data.

## What changed

- **New fuzz target `fat`:**
  - The first byte picks a volume: FAT12 (2 MB), FAT16 (20 MB), FAT32 (70 MB) or exFAT. Each is made once with what a stick has: long and short names, a file over several clusters, and a directory two deep.
  - The rest of the input is edits: (sector, offset, byte), five bytes each, at most 256, in the first 64 Ki sectors, where the boot sectors, the tables and the root directories are.
  - Then the volume is mounted and walked: every entry is listed, found, and read at its start and near its end, four levels deep. Then it is written to: a new file, an edit in place, a directory, a rename, a truncate, a remove and a touch. Then it is mounted again and walked again.
  - The disk is copy-on-write over the volume as made. An input pays only for the sectors it and the writes change, so FAT32 costs no more per run than FAT12.
  - The property: no panic, no endless loop, nothing outside the device read or written.
- **fat `nth_cluster`:** the directory entry's first cluster is checked the way `chain` checks it. Outside 2..clusters+1 it is `Error::Corrupt("a first cluster outside the volume")`.

## Bugs

1. **A file whose first cluster was outside the volume panicked the reader.**
   - Evidence: `fat`, within its first 900 s, gave inputs that all hit `fat/src/boot.rs:87:37: attempt to subtract with overflow` in `Layout::cluster_sector`, called from `read_data`.
   - Cause: a read or write in a file's first cluster took the entry's first cluster as it was written. `chain` checked it, but `nth_cluster`, used by `read_data` and `write_data`, did not. A damaged entry with a size and a first cluster of 0 or 1 underflowed `cluster - 2`.
   - What it means on a real machine: release builds don't check overflow, so the read went to a sector near 2^32 clusters on. One past the last cluster read and **wrote** outside the data area: a write in place could have overwritten other sectors of the stick.
   - Fix: the check above, in `nth_cluster`, so every read and write path gets it.
   - Proof: `a_file_whose_first_cluster_is_outside_the_volume_is_corrupt_not_a_panic` writes a file, sets its entry's first cluster to 0, 1 and 0xFF0 on the disk, and checks that both a read and a write say Corrupt. **Without the fix it fails** (a release read returns Ok with the wrong bytes), which I checked.
2. **The first harness was wrong**, a lesson for the next target. Every input "crashed" with coverage 0: the made volume's paths began with `/`, which the fat crate doesn't take, so making the volume failed. A target whose first run shows coverage 0 is a harness to fix, not a library.

## Tests

- fat: 54 pass, 1 new (the test above).
- `tools/fuzz.sh run 900 fat` before the fix: coverage 7791, about 600,000 runs, 4 crashes, all bug 1 (each replays clean after the fix).
- After the fix, 300 s from that corpus: coverage 8490, about 200,000 runs, no crash, no timeout, no out-of-memory.
- The target runs about 650 runs per second. FAT32's free-cluster count reads the whole table on each mount; that is the cost of fuzzing writes on FAT32 too.

## What is still missing

- exFAT's write path is reached only when the volume says it is writable after the edits. Its upcase table and its bitmap are fuzzed through the edits alone.
- Several volumes in a partition table (MBR/GPT) are another parser, outside this target.

## Testing note

**Not booted.** Nothing changes for a volume whose entries are right: the check only refuses what was read or written out of place.
- `make usbstorage64-test` and any boot that mounts a FAT stick: as before.
- On the host: `cd fat && cargo test --release`, and `FUZZ_JOBS=1 tools/fuzz.sh run 300 fat`.
