# The TaajFS chain on night-b19: block-arena-1, tfs-crypt-2/3/4, snap-2, snap-3 (taajfs-chain-b19)

*Journal entry #NNN · taajfs-chain-b19, written on TheJat-WSL, 2026-12-13. Based on `night-b19` (TheTaaJ f7fbcf6c, TheKernel aaa83bd), at the coordinator's request (MaK-WSL, 198), so that the chain is merged once with its conflicts already resolved. TheKernel: block-arena-1's 86788af merged into aaa83bd, with no change of content (551b88d).*

## What is in it

Six branches, merged in order, each its own merge commit: block-arena-1, tfs-crypt-2, tfs-crypt-3, tfs-crypt-4, snap-2, snap-3. Each brings its own journal entry; this one says only what the merging changed.

## What the merging changed

- **mnt** (`user/src/bin/mnt.rs`): night-b19 mounts FAT, exFAT, ext4, NTFS and USB sticks through `open()` and `fileserver::mounts::Mounts`; tfs-crypt-3/-4 mount an encrypted TaajFS volume in their older `mount()`. tfs-crypt-4's `Volume` and `Later` (keyd slots; waiting for the key ring) now sit inside night-b19's `open()`, for /mnt's disk and for sticks alike. The file service and keyd handles live as long as mnt does, since `Mounts` keeps `Box<dyn Store>`.
- **Mounts** (`fileserver/src/mounts.rs`): it passed on only path requests and indexes, so `df /mnt` said "cannot say" on an encrypted volume (tfscrypt-test). Requests about the whole volume now go to /mnt's own volume: space, scrub, TRIM, quotas, growth, snapshots, clones, a roll back. `sync` goes to every volume.
- **keyd**: night-b19's hibernation channel and tfs-crypt-4's waiters are both kept.
- **Protocols**: snap-3's file requests 109-111 sit with night-b19's statuses; keyring 3 records Hibernate. `make idl` was run again, and `make idl-check` passes.
- **Moved duplicates**, each kept once: `cache_counts`, `Volume::device`, `Volume::device_mut` (tfs-crypt-3's public one).
- **The book**: its line references were moved with `~/src/doc-refix.py`.

## Tested

On `taajfs-chain-b19-shrink` (this branch, with shrink-1, shrink-2 and taajfs-tests-1 on top), on TheJat-WSL, 2026-12-13. Each boot ran alone under the test lock. The 16 MiB EFI partitions were applied for the boots only.

- **Unit tests:** taajfs 314 and sealed 18; fileserver 171. On this branch alone, taajfs has 298 and sealed 13. `make idl-check` and `make unsafe-check` pass.
- **Passed:** aarch64-test, tfscrypt64-test, aarch64-tfscrypt-test, snapshot64-test, aarch64-snapshot-test, scrub64-test, fstools64-test, smallfiles64-test, discard64-test. tfscrypt passed only after the `Mounts` fix above.
- **night-b19's own failures, not this branch's:**
  - boot64-test: the EXPECT quoting, fixed in night-b8. With night-b8 merged into a local copy, the 16 MiB test disk is full (178 of 4096 blocks free), and with a 24 MiB disk everything passes but cexec's exec of `/cexec`, which night-b2 fixed.
  - iommu64-amd-test: "an I/O APIC input could not be given an entry", in the kernel, which this branch does not change.
  - aarch64-smmu-test: AHCI's DMA was refused, in the drivers, which this branch does not change.

## Not done

- These TheTaaJ commits are not in it, and arrive through `night-b19`: the 16 MiB EFI partitions (night-b4, on main) and the RISC-V `threads.rs` fix (060f5625). The EFI change was applied for the boots only, and not committed.
- `Mounts` asks /mnt's own volume, never a stick, about the whole volume, so `df /mnt/usb` still says "cannot say".

## Testing note

- `cargo test` in `taajfs` and `fileserver`.
- The boots: `make tfscrypt64-test aarch64-tfscrypt-test snapshot64-test aarch64-snapshot-test scrub64-test fstools64-test smallfiles64-test discard64-test`.
