# virtio's modern interface

*Journal entry #180 · a step, MaK-WSL/devices' K81. Every virtio driver here spoke the legacy interface (virtio 0.9.5) only: I/O ports on a PCI bus, version 1 of the memory-mapped places. QEMU's devices speak both by default ("transitional"), so that was enough - until a device has its legacy half switched off, as some hypervisors' do and as virtio-gpu (`desktop`'s K123) always does. Now the disk, network card and input drivers speak the modern one (virtio 1.x) too, on both transports.*

## Why

virtio-gpu has no legacy interface at all: K123 waits for this. And a machine whose virtio devices are modern-only - newer hypervisors, `disable-legacy=on` - had no disk and no network.

## How it works

- **`virtio::modern`**, pure logic, tested on the host against simulated devices:
  - `structures`: walks a PCI device's capability list (through any `read` of its configuration space) for virtio's own (vendor capability 0x09): the common configuration, the notify area and its multiplier, the interrupt status byte, the device's configuration - each a BAR, an offset and a length. The first of each kind counts; a list that runs in a circle ends.
  - `start`: the setting-up sequence of virtio 1.x, once for both transports: reset (and wait for it), hello, the features - 64 bits now, VERSION_1 required, FEATURES_OK set and read back (a device that does not take them clears it) - each queue its size (the driver's to choose, up to the device's most), its three parts' addresses, its MSI-X vector (read back: refused is a failure), enabled; ready.
  - `Pci` and `Mmio`: how each step is done on the common configuration's registers, and on a version 2 place's. `Mapped`: registers in a mapped BAR, every access volatile, aligned and inside its structure (outside, a read is 0 and a write nothing).
- **The queues** are laid out as before (`Layout::legacy`), which a modern device accepts: it is told where each part is. Since the DMA memory outlives a driver, it is zeroed before the device is given it - a device that was told DRIVER_OK must not see a ring left by the driver before.
- **`blk`, `nic`**: a modern PCI device (ids 0x1042, 0x1041) has its structures found through `config_read` (K75's device handle), the one BAR they are all in claimed, and is notified at its queue's own offset in the notify area (the offset the device gives, times the multiplier, checked to be inside the area). A version 2 place goes through the same `start` over its registers, and notifies and takes interrupts as version 1. A modern card's frames have a 12-byte header in front, not 10 (`num_buffers`, always there).
- **`hid`**: version 2 places; the questions to the device (what it is, its axes' ranges) come after `start` there, which allows them once the features are agreed, and the legacy ending (status DRIVER_OK alone) is skipped - it would take FEATURES_OK away.
- **init** gives the drivers modern devices too: the modern PCI ids beside the transitional ones, and places of version 1 or 2.
- The drivers say which: "`[blk] virtio disk at 00:04.0, the modern interface: ...`".
- **The test** (`virtio-modern64-test`, in `make test64`): `ip-test.sh` - ARP, IPv4, ping, UDP against two other sides, the card's driver replaced mid-way - with `VIRTIO_MODERN=1`: on the PC a disk and a card with `disable-legacy=on`, on AArch64 places of version 2 (`-global virtio-mmio.force-legacy=false`); and both drivers must have said "the modern interface". `qemu-boot.sh` takes `DISK_DEVICE`, the disk's QEMU model.

## Bugs

**1. My test's simulated configuration space, not the code.** The first run of the host tests failed three of them: the 20-byte notify capability I wrote into the simulated space ran over the start of the next one. Laid out apart, they pass.

**2. `aarch64-test` knew there was no driver for a modern disk.** Its boot with `-global virtio-mmio.force-legacy=false` expected init's "no driver speaks it yet" and no `[blk]` at all - true until this step. Now blk drives the disk; the case (a new `driven` check) wants blk's "the modern interface" line and the disk image unwritten - there is no file system on it. The kernel's own disk test still takes version 1 places only, and says so. init's line is now for a version past 2.

**3. The AArch64 kernel's image passed 4 MiB** (`aarch64-test`, reserved-high: 6123 MiB free, 6124 to 6127 allowed) - blk, nic and hid grew, and they are in the image. K115 hit the same with `term`; the same change here (the image and the bitmap under 8 MiB), word for word, so that the two merge as one.

**4. `unsafe-check` (K112): five unsafe blocks under one SAFETY comment** - `Mapped`'s accesses. Each has its own now.

## How I checked it

- **Host**: `virtio` (QEMU's layout of structures found; no capabilities, no common structure; the first of each kind and a list in a circle; structures in two BARs said to be; the sequence on a simulated device - status in order, features, each queue's size, addresses above 4 GiB, vectors, notify offsets; a legacy-only device, features not taken, a vector refused, a missing queue; a version 2 place given its queue in its own registers and never the legacy page registers; mapped registers kept inside their structure).
- `virtio-modern64-test`: passed at the first run, both machines: `[blk] virtio disk at 00:03.0, the modern interface: 8192 sectors (4096 KiB), a write cache (flushed on commit), queue of 256, MSI-X interrupts`, the card likewise; on AArch64 `[blk] virtio disk at 0xa003e00, the modern interface: ..., queue of 1024, interrupts` - and every network check, the card's driver replaced mid-way included.
- `make test64`: `aarch64-test` and `unsafe-check` failed (bugs 2 to 4); after the fixes `make test64-again` passed both - every part has passed. With main merged in for the night test (K115 to K120 had changed init, hid, the Makefile and aarch64-test.sh too: rule 15), `make test64` again: one part failed, main's - `aarch64-keys-test`'s channel count (34, then 33: a log write and one channel in transit; written into the ps-log-write entry); `make test64-again` then passed it.

## What is still missing

- Structures in more than one BAR (the spec allows it; QEMU puts them in one): refused, with a line saying so.
- A modern device's pin interrupts (INTx, read through the interrupt status byte): only MSI-X, or polling.
- The kernel's own disk self-test on AArch64 still takes version 1 places only; on version 2 it leaves the disk to `blk`.
- virtio-gpu itself (`desktop`'s K123), now unblocked.

## Testing note

```
make virtio-modern64-test
```

| Look for | You should see |
|---|---|
| `build/modern64.log` | `[blk] virtio disk at ..., the modern interface: ...` and `[nic] virtio network card at ..., the modern interface: ...` |
| `build/aarch64/modern.log` | the same, at `0x...` places |

By hand, with `make run64`'s QEMU line: `-device virtio-blk-pci,disable-legacy=on,...`.

Automated: `make virtio-modern64-test`, `make test64`
