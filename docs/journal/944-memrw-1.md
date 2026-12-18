# K281: a disk request without mapping the client's window (memrw-1)

*Journal entry #944 · MaK-WSL/sched, the night of 2026-12-16/17. On `boot-9` (efb0d4de6), which it does not need: it was built in that tree, and its tests and the A/B ran there. TheJat-WSL's mail 226 found that one disk write request of 7-9 blocks takes 310-500 µs in fs's view, where Linux makes a whole file and fsyncs it in ~245 µs on the same QEMU disk. That makes it the largest part of a small file's cost (J115). The disk side is MaK-WSL's (the devices lane), so this entry measured where the time goes and cut the largest part that was TheTaaJ's own.*

## Where a write request's time went (measured before the change)

Measured with probes in `block_service` (temporary, not committed): the TSC read around each step, totals printed every 1000 requests. Run in `QUICK=1 make smallfiles64-test SMALLFILES_LINUX=` (KVM, one CPU, virtio-blk, no IOMMU, so the copy path).

Per transfer, as the driver sees it:

| Step | Time |
|---|---|
| `begin` (the request taken, data copied in, the device started) | 22-30 µs |
| the device (QEMU's own handling, from the doorbell to the interrupt) | 90-101 µs |
| the answer sent | 3 µs |
| from the interrupt to the driver running | ~8 µs |

So the driver's wake is not the cost. The ~100 µs of the device is QEMU's, not TheTaaJ's. Inside `begin`, per write:

| Piece | Time |
|---|---|
| `memory_map` of the client's lent object | 2.7 µs |
| the copy of the data (4.8 KB) | 1.6 µs |
| **`memory_unmap` of it** | **9.6 µs** |
| starting the device and its doorbell (one exit to QEMU) | 10 µs |

**The lent object was 128 KiB (32 pages) for a 4.8 KB write.** fs lends its whole window (`disk::Window`, `SECTORS_MAX` sectors) with every request, and the driver mapped all of it, copied the few KB it needed, then unmapped it. The unmap took 32 pages out of the tables and flushed each from the TLB (`tlb::forget` flushes page by page up to `PAGE_BY_PAGE` = 32). That cost six times the copy itself. A read paid the same at its end.

## What is new

- **Two calls: `MEMORY_READ` (95) and `MEMORY_WRITE` (96)** (`abi::call`, as Zircon's `vmo_read`/`vmo_write`). `memory_read(object, offset, buffer, length)` copies bytes of a memory object into the caller's memory, and `memory_write` the other way. No mapping is made, so there is none to take away and no TLB to flush.
  - The kernel copies each page of the object, through the direct map, straight to or from the caller's pages (`copy_to_user` and the new `process::copy_from_user_to`). There is no kernel buffer, so a user's call never allocates 128 KiB on the kernel heap.
  - The whole buffer is checked first (`check_writable_waiting` / the new `check_readable`), so a bad buffer fails the call before any byte moves. Only a thread of the caller unmapping its own buffer meanwhile can leave a copy half done.
  - **Rights as a mapping's:** a read needs READ. A write needs WRITE and the object not sealed (J58). A write counts as a writer while it copies (`writable_mapped`), so a seal tried meanwhile is refused, as with a writable mapping.
  - **Plain memory only.** A paged object (K88: its pages may be absent) or a device's memory (not RAM to copy through the direct map) answers `WrongType`, and the caller maps it instead. The ABI has no "not supported" error, and `WrongType` is what any non-memory handle gets.
  - At most `abi::MEMORY_COPY_MAX` (128 KiB) a call, because the copy runs with the caller's page tables held. A compile-time assert keeps a disk request's largest (`SECTORS_MAX` × `SECTOR`) within it.
  - `abi::object_pieces(offset, length, page)` cuts a copy at the page edges. It is pure and host-tested (`a_copy_is_cut_at_every_page_edge`, including an offset near `u64::MAX`).
- **`block_service` copies with them** (`copy_from_lent`, `copy_to_lent`), in both the one-at-a-time path (`transfer_many`) and the queued one (`begin`/`finish`). `Answer::Into` no longer holds a mapping between the start and the end of a read, only its length.
  - An object the calls refuse with `WrongType` is mapped, copied and unmapped, as before.
  - The direct path (K80: the device reaches the client's pages through the IOMMU) is unchanged.
  - **One change in behaviour:** a READ_MANY whose handle lacks WRITE was refused before the transfer, when the map failed. Now the read is done and then refused. The answer is the same `BAD_REQUEST`, and a read changes nothing on the disk.
- **echoc checks the calls** (part 10b of the kernel's user self-test, in every boot):
  - a write across a page's edge, seen by a mapping, and read back;
  - past the end, an offset that wraps, a read of nothing;
  - a buffer the program does not have, both ways, and a refused write changing nothing;
  - a write through a handle without WRITE, a read of a channel;
  - a seal after the writes, which proves every writer was let go;
  - part 10: a sealed object read through a READ-only handle, and never written.

## Measured after (the same test, A/B, two runs each)

`QUICK=1 make smallfiles64-test SMALLFILES_LINUX=`, KVM, 1000 files each, µs per file. "Base" is boot-9's tree; "memrw-1" is the same tree with this change, run in the same hour.

| | base, run 1 | base, run 2 | memrw-1, run 1 | memrw-1, run 2 | change |
|---|---|---|---|---|---|
| made, 0 B | 801.3 | 807.3 | 667.9 | 668.5 | **-17%** |
| made, 100 B | 1217.1 | 1212.5 | 997.0 | 1037.7 | **-16%** |
| made, 4096 B | 1077.3 | 1158.2 | 944.0 | 916.1 | **-17%** |
| removed, 0 / 100 / 4096 B | 512-608 | | 481-574 | | -5% |
| made by name (`Files::write`), 0 B | 544.5 | 552.8 | 506.3 | 498.0 | -9% |
| looked up, read | 14.6-41.4 | | 14.8-41.3 | | none (no disk request) |

The A/B ran on the first draft, which copied through a kernel buffer. The review then made it copy page by page (Bugs, below), which only takes a copy away. A file made sends ~15 writes, and each saved its map and unmap (~12 µs), so 130-220 µs a file. Lookups and reads come from fs's cache and do not change, as expected.

## What is left (for K281's row)

- **Starting the device is ~10 µs a request:** the doorbell is one exit to QEMU. virtio's event index (`VIRTIO_RING_F_EVENT_IDX`) would let several requests in flight share one, but fs sends one at a time (`taajfs` J78).
- **The device's own ~100 µs is QEMU's,** with `cache=unsafe`. Linux's guest pays the same per request; it sends fewer requests per file (J115's side, TheJat-WSL's).
- **`MEMORY_READ`/`WRITE` for other services:** fs's own client calls, and the network and audio services that take lent buffers, may map whole objects per request too. Not looked at here.

## Bugs

None found. The review of the first draft changed two things before any test:
1. It copied through a kernel buffer of up to 128 KiB, allocated on the kernel heap by any program's call. Now it copies page by page with no buffer.
2. `memory_write` could stop half way on a bad buffer. Now the buffer is checked whole first, as `memory_read`'s is, and echoc proves a refused write changes nothing.

## Testing note

- Host: `abi`'s 85 tests (`a_copy_is_cut_at_every_page_edge` new); the kernel builds for x86-64 and AArch64 with no new warning.
- Host: the kernel's 644 tests (`cargo test --lib`), unchanged.
- Boots, all passed on the final code (KVM for x86-64; AArch64 and RISC-V emulated): smp64 (echoc's part 10b, on every boot of it), ahci64, nvme64, diskfail64, sdhci64, virtio-modern64, trimdisk64, fstools64, fsbench64, fs-suspend64, tfscrypt64, iommu64 (the direct path, K80), usb64 (usbstorage), boot64, aarch64-test (blkcheck, echoc), riscv64-disk-test, riscv64-test (echoc).
- Measured: `QUICK=1 make smallfiles64-test SMALLFILES_LINUX=`, two runs on each side (above).
