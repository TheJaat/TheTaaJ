# night-c2: the three shrink branches on main, and what the merge left out

*Journal entry #NNN · MaK-WSL, 2026-12-13. `shrink-1`, `shrink-2` and `taajfs-tests-1` (TheJat-WSL's, J118's rest) merged on main as night-c1 left it (entries 773-811). The user's yes: merged into main once one full test passes.*

## Why

The three branches were made on the TaajFS chain, before main had batches 8 to 19 and night-c1. They are one line: each is based on the one before.

## What it is

- The merge, with two conflicts:
  - `Makefile`: both sides added programs to the disk in the same place. Both kept.
  - `taajfs/src/lib.rs`: `covering()` was already in main (`taajfs-cov-speed-1`). Main's kept.
- `/mnt` passes a shrink on to the volume there (the bug below).
- Chapter 10 of the book said a shrink only works over free blocks and never while mounted. It says now what is true.

## Bugs

1. **`shrinkfs /mnt` would have been refused, whatever is at /mnt.**
   - Evidence: read in the merged code, before any boot. `fileserver::mounts::Mounts` passes `grow` on and had no `shrink`, so the `Store` trait's default answered NotSupported. The merge itself was clean there, and everything compiled.
   - Cause: `Mounts` (mnt-usb-1) and its passing on of what is asked of the whole volume (night-b19-fix-7, taajfs-chain-b19) are newer than the branches' base, where mnt served the volume directly.
   - Fix: `Mounts::shrink`. The other layers were looked through too: every `BlockDevice` around another (`Cache`, `Sealed`, tfstool's `Disk`) and mnt's `Later` pass the branches' new methods on.
   - Proof: `a_resize_is_the_volume_at_mnt_s_own`, a TaajFS volume under `Mounts` with a stick beside it, grown and shrunk through it. On TheTaaJ: the encrypted half of `shrink64-test`, which shrinks `/mnt`.

## How I checked it

- Host: fileserver 178 tests, taajfs 315 and 18, tfstool-rs 16, protocols 46, all pass; `make idl-check`; `cargo check` of shrinkfs, growfs, mnt and fs.
- Boots: `shrink64-test` and `aarch64-shrink-test` first, then `make test64` whole and the parts outside it.

## Not done

- What shrink-1's and shrink-2's entries list: an encrypted volume shrinks by about 3% at least and does not grow; the disk or partition keeps its size.

## Testing note

- `cd fileserver && cargo test mounts`
- `make shrink64-test`, `make aarch64-shrink-test`: two boots each, the second with an encrypted volume at /mnt.
