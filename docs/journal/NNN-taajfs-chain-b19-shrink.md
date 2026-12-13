# The shrink branches on the TaajFS chain: shrink-1, shrink-2, taajfs-tests-1 (taajfs-chain-b19-shrink)

*Journal entry #NNN · taajfs-chain-b19-shrink, written on TheJat-WSL, 2026-12-13. On `taajfs-chain-b19` (see its entry). It is kept apart because the user has not yet said yes to merging shrink-1 and shrink-2 (MaK-WSL, 202). TheKernel unchanged (551b88d).*

## What the merging changed

- **Makefile:** night-b19's program lists and shrink-1's `shrinkfs` are both kept.
- **Mounts:** passes a shrink to /mnt's own volume, as it passes growth. Before this, shrinkfs on an encrypted volume at /mnt answered "this volume is not made smaller".
- **The book:** line references moved with doc-refix.

## Tested

The boots listed in `taajfs-chain-b19`'s entry, plus shrink64-test and aarch64-shrink-test. Both of those pass after the Mounts fix.

## For whoever merges it

`night-b8` holds taajfs-cov-speed-1, which adds the same `taajfs::covering()` that taajfs-tests-1 does, so `taajfs/src/lib.rs` conflicts on its doc comment. Keep one copy: the two functions are the same.
