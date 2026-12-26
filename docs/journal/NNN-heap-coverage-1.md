# heap-coverage-1: the heap crate's host tests cover all its lines again - `make coverage` passed its floor of 99%

## Why

`make coverage` failed on the `heap` crate after malloc-large-1: **98.4% of its lines against a floor of 99%** (tools/coverage-floor). The floor only rises (J96, journal entry 137); a crate under it means code was added without tests. This step adds the tests - it does not lower the floor, and changes no code outside `#[cfg(test)]`.

## Bugs

### 1. malloc-large-1 left the heap crate under its coverage floor

- **Evidence**: on `malloc-large-1` (ea942bda0), `python3 tools/coverage.py heap`:
  ```
  crate              lines   funcs of lines  floor  seconds
  heap               98.4%   91.7%      384     99        9  BELOW ITS FLOOR
  coverage: FAILED - a crate's tests failed or were skipped, or it fell below its floor
  ```
  On main, before malloc-large-1, the crate was 99.1% of 342 lines: three lines uncovered, just inside the floor. The lines with no hits, from the same run's llvm-cov export (test items left out, as coverage.py counts):
  - `heap/src/fresh.rs` 88-90: `impl Default for Fresh` (`Fresh::new()`), added by malloc-large-1 - there for clippy's `new_without_default`, and never called (user/src/allocator.rs uses `Fresh::new()`, a `const fn`, in a static);
  - `heap/src/lib.rs` 110: `add_region`'s return for a region with no whole 16-byte unit in it;
  - `heap/src/lib.rs` 216: `release_tail`'s walk past a free block that is not the last;
  - `heap/src/lib.rs` 224: `release_tail`'s None when the last free block ends before the heap does.
- **Cause**: malloc-large-1 added 42 counted lines (`heap::fresh`, `block_bytes`, `pages_inside`, `zero`); its tests cover all of them but the three of `Default`. With the 3 older uncovered lines that is 6 of 384: 98.4%. The older three had only fitted under the floor because the crate was smaller.
- **Fix**: three tests, each asserting what the code must do, not only running it:
  - `fresh::tests::the_default_follows_nothing_and_regions_end_where_they_say`: `Fresh::default()` is an empty table - nothing fresh at 0 or anywhere until a region is added; a region's end is not in it; its last unit is fresh and raises the mark; a region whose end would pass the top of the address space ends at `usize::MAX` (saturating) and so still holds its blocks, as does a block whose end saturates, after which the mark is at the top.
  - `tests::a_region_without_a_whole_unit_adds_nothing`: regions of 30 bytes at +1, 15 at +64 and 0 bytes round to nothing - total 0, no (empty) free block in the list, nothing allocated; 31 bytes at +1 hold exactly one unit, handed out at +16.
  - `tests::a_free_tail_is_found_past_the_other_free_blocks`: `release_tail` with no free block is None; with the only free block before memory in use, None and nothing changed; with two freed pages before the free tail, the tail is released (12 of 16 pages) and the two freed pages stay the heap's, handed out first-fit afterwards, then nothing.
- **Proof**: `python3 tools/coverage.py heap` after: **100.0% of 384 lines** (functions 92.7%: the rest are the tests' own closures and generic copies), `coverage: every crate at or above its floor`. Six hand mutations, each caught by a new test (then put back): `Fresh::default()` following a region over all memory (caught: "no region yet"); a region's end counted inside it (`<=`, caught by the new test and the old `the_mark_rises...`); a region's end wrapping (`wrapping_add`, caught: "a region whose end saturates"); `add_region` adding an empty region (`end < aligned`, caught: "an empty block was put in the list"); `release_tail` without its end check (caught: "the free block is not at the end"); `release_tail` not walking past the first free block (caught: it found no tail).

## Tests

Only what was run, on MaK-WSL, 2026-12-26; builds under `systemd-run ... CPUQuota=300% ... nice -n 15`, no boots (host tests only: nothing outside `#[cfg(test)]` changed):

- **`cd heap && cargo test`: 30 passed** (27 before, three new); `cargo clippy --all-targets`: clean.
- **`python3 tools/coverage.py heap`**: 98.4% before, 100.0% after (Bugs, 1).
- The six hand mutations (Bugs, 1, Proof).
- `tools/journal-check.py`, `tools/ready-check.py`.

## The goals

- Reliable: the floor holds as it was meant to; the heap's edge cases - empty regions, regions at the top of the address space, a free tail behind other free blocks - are now checked, not only run.

## Testing note

```
cd heap && cargo test
python3 tools/coverage.py heap
```

`cargo test` ends `30 passed`; coverage prints `heap 100.0%` and `every crate at or above its floor`.
