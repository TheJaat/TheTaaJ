# Byte order: every device's structures little-endian, and a big-endian CPU to prove it

*Journal entry #232 · K163, the `arch` lane (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by night, with quick checks only. The item: "byte-order clean: every place that reads memory as bytes goes through the explicit little-endian helpers; a big-endian architecture in CI to keep it so".*

## Why

TheTaaJ runs on two little-endian CPUs. The architectures the `arch` lane is to add include big-endian ones: s390x, PowerPC64's big-endian build (K171, K172). Code that reads a number from memory in the CPU's own order, where a format or a device says little-endian, gives the right answer on every machine TheTaaJ runs on today, and a wrong one on the first big-endian machine. No test can show it on a little-endian CPU, so it would wait for that port, years of code later.

## How it was looked for

1. **By reading:** every native-order read (`from_ne_bytes`, `read_volatile` of a `u16`/`u32`/`u64`, `transmute`, a pointer cast to a number) in the kernel, `abi`, the crates, the driver programs and libc. Most were already right:
   - the device tree is read big-endian on purpose (`devicetree.rs`), and so is a firmware register (`main.rs`);
   - libc's stack guard is random bytes, which have no order; C's `sa_family` is in host order by definition;
   - the x86-only code (the APIC, `transmute`s in `arch/x86_64`) cannot run on any other order.
2. **By running:** every crate's tests, as a big-endian CPU. `cargo +nightly miri test --target s390x-unknown-linux-gnu` runs a crate's tests in Miri, Rust's interpreter, as that machine. That needs no cross compiler and no emulator, only the nightly toolchain this machine already had.

## What was wrong

All of it in the drivers' shared memory: what a device and its driver read and write in DMA memory, which every specification here defines as little-endian.
- **virtio's modern interface** (virtio 1.0, K81): its rings and descriptors are little-endian. The queue wrote them in the CPU's order.
  - The legacy interface (0.9.5) is different: the guest's own order. So the queue now knows which it serves: `Queue::new` for a legacy device, the CPU's order as before; `Queue::modern` for a modern one, little-endian. blk and nic use `modern` where they set up a modern device.
- **virtio's block request header** was always little-endian, also for a legacy device, which would have read the sector number from the wrong bytes. It now follows the device: `block::header(kind, sector, little_endian)`.
- **NVMe**: commands, completions and lists, written as native words. 12 of nvme's 14 tests failed as s390x: the simulated controller read opcode 0 where the driver had written 6.
- **xHCI** (USB): rings, contexts and tables, the same. 21 of usb's 25 tests failed: an address came out as one below the DMA memory.

And the device registers: virtio-mmio's and virtio's modern registers, NVMe's, xHCI's, AHCI's and the e1000's are little-endian. They are read through `from_le` and written through `to_le` in the virtio crate, each driver program (blk, nic, nvme, usb, ahci, e1000) and the kernel's virtio-mmio probe. On a little-endian CPU both are nothing: these drivers compile to what they did.

virtio's tests had passed as s390x before any of this: its simulated device read the rings in the CPU's order, as wrongly as the driver wrote them, so the two agreed. With the driver right, two tests showed their own assumptions: the mapped-registers test read a register's bytes back as a native `u64`, and the simulated disk, a legacy device, now gets the header in the CPU's order it reads. A new test checks a modern queue's rings byte by byte, which only a big-endian run can tell apart.

## What keeps it so

**`make bigendian-test`**, a part of `make test64`: every crate tested on the host, tested again as s390x under Miri:
- **whole:** `abi`, `net`, `virtio`, `ahci`, `e1000`, `nvme`, `usb`, `registry`, `syslog`, `acpi`, `heap`, `input`, `console`, `gfx`, `gui`;
- **where the bytes are**, for crates whose tests take an interpreter too long: taajfs's `format`, `partition` and `cache` (every on-disk field goes through them; the volume logic above only calls them), the file server's protocol and stores in memory (not its disk store's, which builds volumes), and crypto's standards' examples and AES, scalar and constant-time tests (not the Wycheproof and OpenSSL comparisons).

Miri's own checks (stacked borrows, validity) are off: they ask about something else and make it ten times slower. Each crate is a part of its own, so they run at once: 314 s in all, the longest nvme's. A machine without a nightly Rust with Miri says `bigendian-test: skipped` and passes. One test is not run there: virtio's 70,000 requests that make its ring indexes wrap, minutes under Miri, and nothing to do with byte order.

## In other lanes' files

- The `devices` lane's: the virtio, nvme and usb crates; the driver programs blk, nic, nvme, usb, ahci and e1000; `kernel/kernel64/src/mmio_devices.rs` (TheKernel). None is on MaK-WSL's list for tonight.
- **For MaK-WSL:** `user/src/bin/hid.rs`, the virtio input driver (desktop lane), sets up its queue with `Queue::new` on a modern device too. It is left as it is tonight, as K46 may be changing that file: it should be `Queue::modern` where it uses the modern interface, as blk does. K123's virtio-gpu, when it comes, the same. `make bigendian-test` holds gfx, gui, input and console already, and all four pass.

## Checked

- **`make bigendian-test`:** passes. Before the fixes, run the same way: nvme 2 of 14 passed, usb 4 of 25.
- `cargo test` in each crate changed (natively): pass.
- Boot tests, every driver changed: `boot64-test`, `ahci64-test`, `nvme64-test`, `usb64-test`, `virtio-modern64-test` (legacy and modern virtio, both CPUs), `e1000-64-82540em-test`, `net64-test`, and `aarch64-test` (virtio-mmio on AArch64): pass.
- The full `make test64` is for the night.

## Testing note

| Do | You should see |
|---|---|
| `make -j12 bigendian-test` | `bigendian-test passed: every crate's tests as s390x` (or `skipped` without Miri) |
| `cd nvme && MIRIFLAGS="-Zmiri-disable-stacked-borrows -Zmiri-disable-validation" cargo +nightly miri test --target s390x-unknown-linux-gnu` | 14 passed |

Automated: `make bigendian-test` (part of `make test64`).
