# taajfs's tests: faster under coverage, and the error paths tested (taajfs-tests-1)

*Journal entry #814 · taajfs-tests-1, written on TheJat-WSL, 2026-12-12. Based on `shrink-2`. Tests and `tools/coverage.py` only; no change to what taajfs does. The coverage switch also went to MaK early, on its own, as `taajfs-cov-speed-1` (from `night-b5`).*

## Why

taajfs sat just above its coverage floor (95.1% on shrink-2; 94.98% on night-b4, below it). The lines no test reached were mostly error paths: damage a check or a mount must find, and requests a volume must refuse. Its tests also took 17 minutes under coverage in MaK's full test, dominated by a few long ones.

## What it is

**1. Under coverage, the longest tests run fewer rounds (`TAAJ_COVERAGE`).** `tools/coverage.py` sets the variable; `taajfs::covering()` (unit tests) and `covering()` in `tests/sealed.rs` read it. Each test does the same work, on fewer rounds, so it reaches the same lines. `cargo test` runs every one of them in full.

| Test | Under coverage |
|---|---|
| a power cut at every write of a shrink that moves | a cut at every fifth write |
| a scrub of 50,000 files | 10,000 files, the same stack and step bounds |
| a flipped bit in any block | a quarter of the blocks besides the superblocks; every kind still damaged |
| no block key used twice | 2,500 rounds instead of 12,000 (31,000 seals) |
| every version checks clean | split in two tests (earlier and later versions), side by side, always |

**2. taajfs's coverage tests are built at opt-level 1** (`OPTIMIZED` in `tools/coverage.py`; other crates as they were). They count the same 8394 lines; the function figure falls (50.6% to 44.8%) because inlined functions no longer count as their own, so the line figure is the one the floor reads.

**3. Tests of the error paths, each checking what the error does:**
- **check:**
  - an entry naming a block that is no inode, or another file's inode;
  - a size past a file's blocks;
  - a data block past the volume, or another file's;
  - an entry of a kind version 7 doesn't hold.
  
  Each is found on its own path, and a repair removes those files and nothing else.
- **check, free map:** a map index that is not one, one of the wrong chunk count, and one outside the volume are each found as the map, and made again with the same free count. Either superblock slot alone is taken as live and checks clean.
- **volume:**
  - a directory chain leaving the volume or looping, under a mounted volume: refused, nothing committed, the rest reads;
  - a name for a directory past the volume;
  - a file whose block is no inode (`Magic`);
  - a generation at its last value: nothing committed;
  - attributes with a bad name or value: refused, the old ones kept;
  - a scrub whose volume lost its copies: `NoCopies`, and commits stop telling it; `scrub_stop` does the same;
  - every `Error` says what went wrong.
- **sealed device:**
  - a seal tree piece unreadable in one copy is read from the other; unreadable in both, the disk's error;
  - a never-written block reads as zeros whatever the disk holds;
  - the superblocks read in a run, and from the medium;
  - discards off reach nothing;
  - a key name that is not one is refused;
  - a superblock of another size, unasked, is refused, and so is a shrink past the room; block 0 is unchanged;
  - key slots work through a cache.
- **B-tree indexes:** a header with no name or a root of 0, and a height one too many. A root with no keys, with keys out of order, naming a child twice, naming one past the nodes or itself, or with two children swapped. The free list naming a node in the tree, and a node made free while still named. Each is refused, saying where.
- **names map:** two numbers for one name, a directory's way up looping, missing, or a file's record too short. Each is refused on the change or lookup through it.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How a test knows | An environment variable, read at run time | `cfg(coverage)`: needs a RUSTFLAGS `--cfg` and a lint exception for every crate; no other crate here has one |
| What is cut | Rounds of the same work: strides, fewer files, samples | Skipping tests under coverage: their lines would go uncovered |
| opt-level 1 | taajfs only, measured first: same lines, same per cent | Every crate: their figures would move, unmeasured |
| Damage | Forged where nothing checks it: version 7 blocks, under a mounted volume, B-tree and names nodes in memory | Version 8 forgeries: each would need every check above rewritten |

## How I checked it

- `cd taajfs && cargo test`: 313 unit tests and 18 sealed ones pass, all at full size (`TAAJ_COVERAGE` unset).
- `tools/coverage.py taajfs`:

  | | Before (shrink-2) | After |
  |---|---|---|
  | Lines | 95.1% | 96.5% |
  | Seconds, build included | 304 | 129 |

  The 8394 lines counted are the same.
- fileserver: 88.9%, unchanged.
- On `night-b5` (`taajfs-cov-speed-1`, its own measurements), the test program takes 883 s of CPU before and 315 s after; the wall time on 24 cores goes from 125 s to 24 s.
- `make unsafe-check` passes.

## Not done

- **About 290 lines are still not reached.** They are mostly:
  - repair's own failure paths (a repair that cannot write);
  - version-8 damage behind checks;
  - `Display` of device errors with codes;
  - partition table edge cases.

  MaK's list was of night-b4's line numbers; I measured this tree's instead.
- **The function figure fell at opt-level 1** (inlining). If the floor ever reads functions, taajfs's would need a figure of its own.

## Testing note

- `cargo test` in taajfs runs everything whole. `TAAJ_COVERAGE=1 cargo test` runs it as coverage does.
- `python3 tools/coverage.py taajfs`: about two minutes.
