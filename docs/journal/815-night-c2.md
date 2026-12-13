# night-c2: the three shrink branches on main, and what the merge left out

*Journal entry #815 · MaK-WSL, 2026-12-13. `shrink-1`, `shrink-2` and `taajfs-tests-1` (TheJat-WSL's, J118's rest) merged on main as night-c1 left it (entries 773-811). The user's yes: merged into main once one full test passes.*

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

2. **`intremap64-test`: "the PIT measured the TSC -8784 ppm from the rate stated".**
   - Evidence: the first full run of this branch (c3, under its own load). The boot's line: KVM's rate 2918398000 Hz, the PIT's 2892760760 Hz, "PIT windows kept 8+8 of 8+8, spread 2511724 ppm". Other boots' spreads are mostly 200 to 2600 ppm.
   - Cause: the measuring stops at 3 clean windows of each length, so 8 kept of 8 means a length had none: the host stopped the vCPU in every one. All are then used (tsc-3), and the figure is rough. The clock was right: it runs at the rate KVM states. Only the check judged that rate by a spoilt ruler.
   - Fix: the boot line says ", none clean: the PIT's rate is rough" when a length had no clean window, and check-boot.sh holds such a boot to 20% instead of 1000 ppm (the worst seen under load was 8.6%, tsc-3's entry). Every other boot is held to 1000 ppm as before.
   - Proof: the check's lines over the failed boot's line: as it was, refused; with the new words, accepted; 50% out with the new words, refused; 1500 ppm out without them, refused.

3. **`intremap64-test`: "running programs left processes, threads or channels behind".**
   - Evidence: the second full run (c3 again). The first `ps` had 136 channels and the last 134, so nothing was left behind; the same processes and threads. logd held 4 handles and then 3, fs 16 and then 14, blk 10 and then 9. Two other boots of the same test had 134 channels and 3, 14 and 9 at both.
   - Cause: the first `ps` found a log write on its way to the disk. check-boot.sh lets that difference through (entry 179), but only with two handles in the disk's driver: the channel to answer on, and the memory lent. A flush lends no memory (`block_service`'s `lent`), so the driver had one.
   - Fix: the driver may differ by one or by two. Everything else is as strict: logd by one, fs by two, two channels, nobody else.
   - Proof: the rule over the failed boot's log: let through. Over that log changed, refused each time: the driver with three or none, the shell with one more, logd with none, three channels.

## How I checked it

- Host: fileserver 178 tests, taajfs 315 and 18, tfstool-rs 16, protocols 46, all pass; `make idl-check`; `cargo check` of shrinkfs, growfs, mnt and fs.
- Boots: `shrink64-test`, `aarch64-shrink-test`, `fstools64-test`, `tfscrypt64-test` and `snapshot64-test` passed on the merge; then `make test64` whole and the parts outside it.

## Not done

- What shrink-1's and shrink-2's entries list: an encrypted volume shrinks by about 3% at least and does not grow; the disk or partition keeps its size.

## Testing note

- `cd fileserver && cargo test mounts`
- `make shrink64-test`, `make aarch64-shrink-test`: two boots each, the second with an encrypted volume at /mnt.
