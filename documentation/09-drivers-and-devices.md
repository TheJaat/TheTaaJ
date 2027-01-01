# 09. Drivers and devices

This chapter is about the programs that talk to hardware: disks, network cards, USB controllers, sound cards, a virtual graphics card, and the chipset's power switch. In TheTaaJ every one of them is an ordinary user-space program, started and watched by `init`. The chapter explains how the kernel finds devices and hands each one to such a program, how the program reaches the device's registers, its interrupts and memory the device can write, and how the system stays safe when a driver crashes in the middle of a write. Read [01-overview](01-overview.md), [04-memory](04-memory.md), [07-ipc-and-capabilities](07-ipc-and-capabilities.md) and [08-services-and-supervision](08-services-and-supervision.md) first: this chapter uses handles, channels, memory objects and `init`'s restarts without explaining them again. The file system that sits on top of the disk drivers is in [10-storage-and-file-systems](10-storage-and-file-systems.md), the network stack on top of the card drivers in [14-networking](14-networking.md), and the screen and input in [15-graphics-desktop-and-input](15-graphics-desktop-and-input.md). The AArch64 side of interrupts and the device tree is covered more fully in [17-aarch64-and-portability](17-aarch64-and-portability.md).

A note on names used below. The project's work items have names like K75 or K9; the journal entries say which item each step built. They are mentioned here only so that you can find them in the journal.

---

## 1. What a device driver is, and why it lives outside the kernel

### The idea

A **device** is a piece of hardware that is not the CPU or main memory: a disk controller, a network card, a USB controller. Software controls a device through three things:

1. **Registers.** A device exposes a few small storage cells that software reads and writes. Writing one may mean "start", reading another may mean "are you finished?". On a PC some devices have registers in a separate address space, **I/O ports**, reached with the special instructions `in` and `out`. Most modern devices put their registers in the normal physical address space: this is **memory-mapped I/O (MMIO)**. A load from such an address is a question to the device, not a read of RAM.
2. **Interrupts.** When a device has finished something, it signals the CPU. The CPU stops what it is doing and runs an **interrupt handler**. Without interrupts the software would have to ask the device again and again (**polling**).
3. **Memory the device reads and writes by itself.** A fast device does not move data through its registers. It reads and writes main memory directly, without the CPU. This is **DMA (direct memory access)**. The software tells the device a **physical address** (the real address in RAM, not the virtual one a program sees) and a length.

A **device driver** is the code that knows one kind of device: which registers mean what, in which order to set it up, how to give it work and how to know when the work is done. It turns "read sector 4096" into register writes and memory structures that this one kind of hardware understands.

In a **monolithic kernel** (Linux, the BSDs, Windows) drivers run inside the kernel, with full privileges. That is fast and simple: a driver can touch any register and any memory. It is also the most common cause of kernel crashes. A bug in a sound driver can corrupt the file system's memory, because they share one address space.

In a **microkernel** the kernel keeps only the mechanisms that must be privileged (address spaces, threads, message passing, interrupts as objects), and drivers run as normal processes in **ring 3** (user mode; see [03-x86_64-cpu](03-x86_64-cpu.md)). A driver that crashes is one process that ended. A supervisor can start it again. The price is that each driver must be *given* access to exactly its device, and every interaction with the rest of the system is a message.

### An analogy

A building with a security desk. Contractors (drivers) do the real work on the boiler, the lifts and the alarm. The desk (the kernel) does not know how to fix a boiler. It knows which room each contractor may enter, gives each one the keys to that room only, and phones them when the boiler's alarm rings. If a contractor makes a mess, it stays in that room, and the desk can send a new contractor.

Where it stops being accurate: some of these "rooms" have a door that opens onto the whole building. A device doing DMA can write to any address it is told. Keys to its registers are, in effect, keys to all of memory, unless a second guard (the IOMMU, section 7) watches what the device itself does.

### How TheTaaJ does it

The kernel's own description of the split is the first comment of `kernel/kernel64/src/interrupts.rs`:

`kernel/kernel64/src/interrupts.rs:1-6`
```rust
//! What interrupts do, independent of the hardware that raises them.
//!
//! Handlers here run with interrupts disabled, on whatever stack was
//! interrupted, so they do the minimum: count a tick, or note that a
//! device interrupted and wake its driver. Device drivers run in user
//! mode; the kernel never touches their hardware.
```

Every driver is a program in `user/src/bin`: `blk` (virtio disks), `ahci` (SATA), `nvme`, `nic` (virtio network), `e1000` (Intel network), `usb`, `usbhid`, `usbstorage`, `audio`, `mixer`, `gpu`, `power`, and a test driver `edu`. Each gets from `init` a small set of handles. The very first disk (journal entry 014) summed up what a driver needs:

> A driver needs exactly three things - registers, memory the device can reach, an interrupt - and each can be a capability.

The overall picture, today:

```
   kernel                            init                         driver program (ring 3)
   ------                            ----                         -----------------------
   finds devices (PCI scan,   ─►  for each device: a "pci"   ─►  asks its device handle for
   device tree)                   description + a device          - a BAR (registers)
   one device handle each         handle; looks the device        - an interrupt line
                                  up in the driver table;         - bus mastering (DMA on)
                                  asks for DMA memory;          then serves a protocol
                                  starts the driver               (abi::block, abi::nic, ...)
                                                                  to fs, net, the display
```

Most of the logic of each driver is not even in the program. It is in a **crate** (a Rust library) beside it: `virtio/`, `ahci/`, `nvme/`, `e1000/`, `usb/`, `hda/`, `acpi/`. Each crate is written against a small **trait** that stands for "the hardware", and is tested on the host computer against a simulated device. A *trait* in Rust is a set of method signatures that a type promises to provide; code written against a trait works with any type that implements it. Here is the AHCI one:

`ahci/src/lib.rs:863-873`
```rust
/// The controller as the driver reaches it: its registers (offsets into
/// ABAR), and a way to wait.
pub trait Hba {
    fn read(&mut self, register: usize) -> u32;
    fn write(&mut self, register: usize, value: u32);
    /// Waits a little: until the controller interrupts, or a tick
    /// passes - whichever is first. Polled, it may return at once.
    fn pause(&mut self);
    /// The time, in ticks (100 a second), for the waits' limits.
    fn ticks(&mut self) -> u64;
}
```

In the real driver the type behind `Hba` does volatile reads of mapped device memory. In the host tests it is `Sim`, a simulated controller that checks every rule of the standard and panics on the first one broken. The driver code (`Disk<H: Hba>`) is *generic*: the compiler makes one copy for each type it is used with (*monomorphization*), so the real driver pays nothing for the test version.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where drivers run | Ring 3, one program per driver, supervised by `init` | In the kernel: a driver bug would crash the whole system. In ring 3 a crash costs one process, which is restarted (section 16) |
| Where the device logic lives | A crate per device kind, tested on the host against a simulated device | Logic in the program only: it could be tested only by booting QEMU, where "a mistake is a device that silently never answers" (entry 014) |
| What the kernel knows about devices | Only the bus (PCI, the device tree) and generic mechanisms | Knowing each device kind: every new driver would be a kernel change (entry 171 removed the last such list) |

### See it work

On the host, every device crate has its tests (counts as of this writing, from the `#[test]` functions in each crate):

```
cd ahci && cargo test      # 27 tests against the simulated SATA controller
cd nvme && cargo test      # 25 tests against the simulated NVMe controller
cd usb && cargo test       # 37 tests against a simulated xHCI controller and devices
cd acpi && cargo test      # 10 tests; ends "test result: ok. 10 passed"
```

On TheTaaJ (`make run64`), `ps` lists the drivers among the other services; `blk` is there when the machine has a virtio disk.

### Read more

- [014 The Disk: PCI, MSI-X, DMA Memory and a virtio Block Driver in User Space](../docs/journal/014-the-disk.md)
- [059 One driver, two machines](../docs/journal/059-one-driver-two-machines.md)

---

## 2. Finding devices: PCI, PCI Express and the device tree

### The idea

Before a driver can run, the system must know which devices exist. There are two ways.

**A bus you can ask.** **PCI** (Peripheral Component Interconnect) and its modern form **PCI Express (PCIe)** are buses with a standard way to list what is on them. Every PCI **function** (one logical device; a physical card can have up to 8) has a **configuration space**: 256 bytes of registers (4096 on PCIe) at an address made of a **bus** number (0-255), a **device** number (0-31) and a **function** number (0-7), written `bus:device.function`, for example `00:04.0`. The first bytes say:

- the **vendor ID** and **device ID**: who made it and which model (`1af4:1001` is a virtio disk);
- the **class code**: three bytes, class, subclass and programming interface. `01.06.01` is "mass storage, SATA, AHCI 1.0"; `01.08.02` is NVMe; `0c.03.30` is an xHCI USB controller;
- the **command register**: switches for "answer I/O port accesses", "answer memory accesses", and "may do DMA" (*bus mastering*);
- six **BARs** (base address registers): where the device's own registers are, as a range of I/O ports or of physical memory;
- a pointer to a **capability list**: a linked list of optional features, each with an ID. MSI (ID 0x05) and MSI-X (ID 0x11) are two of them.

On a PC, configuration space is reached through two I/O ports: write the address to `0xCF8`, then read or write `0xCFC`. PCI Express also maps all of it into memory (**ECAM**, a MiB per bus).

A BAR's **size** is not stored anywhere. It is found by a ritual: write all ones to the BAR, read it back, and see which low bits stayed zero. The device hard-wires those bits, so the size is the lowest bit that "stuck". Then the original value is written back.

**A description you are given.** Many ARM boards have no bus to ask. Devices sit at fixed addresses chosen by the board's designer. The firmware or boot loader passes a **device tree**: a data structure that says "at this address there is something compatible with X, using interrupt Y". It describes *places*, not what is plugged in. QEMU's AArch64 `virt` machine describes 32 places for **virtio-mmio** devices whether or not anything is in them.

A **bridge** is a device that connects one bus to another. On a PC the firmware numbers the buses behind bridges and opens their address windows before the operating system starts. On a machine started without firmware, the operating system must do it.

### An analogy

PCI is a hotel with a reception desk: you ask "who is in room 4?" and get a name, a job title and a list of extras. The device tree is a map of a street with 32 numbered plots: the map says where a house may stand, and you have to walk to each plot to see if a house is there and read its nameplate.

Where it stops being accurate: in a hotel the guest cannot move rooms. A PCI device's BARs can be moved: the system (firmware or kernel) decides where its registers appear in the address space.

### How TheTaaJ does it

**Configuration space as a trait.** All PCI logic is in `kernel/kernel64/src/pci.rs`, which is part of the kernel's library crate (`kernel64::pci`), so it runs in host tests against a simulated bus. Only the port access is real hardware code (`arch/x86_64/pci.rs`, ports `0xCF8`/`0xCFC`; on AArch64 the ECAM).

`kernel/kernel64/src/pci.rs:56-68`
```rust
/// Reads and writes of configuration space, in aligned 32-bit words.
pub trait ConfigSpace {
    fn read32(&mut self, address: Address, offset: u8) -> u32;
    fn write32(&mut self, address: Address, offset: u8, value: u32);

    fn read16(&mut self, address: Address, offset: u8) -> u16 {
        (self.read32(address, offset & !3) >> ((offset & 2) * 8)) as u16
    }

    fn read8(&mut self, address: Address, offset: u8) -> u8 {
        (self.read32(address, offset & !3) >> ((offset & 3) * 8)) as u8
    }
}
```

`read16` and `read8` have bodies in the trait itself: they are **provided (default) methods**. A type that implements `ConfigSpace` writes only `read32` and `write32` and gets the other two for free.

**The scan** is brute force: every bus, every device slot, and the functions of each.

`kernel/kernel64/src/pci.rs:104-142`
```rust
/// Every function on every bus. Brute force - 256 buses x 32 devices -
/// rather than following bridges: simpler, and still only a few thousand
/// reads, once, at boot.
pub fn scan(config: &mut impl ConfigSpace) -> Vec<Device> {
    scan_buses(config, 0..=255)
}

/// `scan`, of the buses `buses` only: an ECAM's (K167) may be fewer.
pub fn scan_buses(config: &mut impl ConfigSpace, buses: core::ops::RangeInclusive<u8>) -> Vec<Device> {
    let mut found = Vec::new();
    for bus in buses {
        for device in 0..32u8 {
            let first = Address { bus, device, function: 0 };
            if config.read16(first, VENDOR) == 0xFFFF {
                continue; // nothing in this slot
            }
            // Bit 7 of the header type: more than one function.
            let functions = if config.read8(first, HEADER_TYPE) & 0x80 != 0 { 8 } else { 1 };
            for function in 0..functions {
                let address = Address { bus, device, function };
                let id = config.read32(address, VENDOR);
                if id & 0xFFFF == 0xFFFF {
                    continue;
                }
                let class = config.read32(address, CLASS);
                found.push(Device {
                    address,
                    vendor: id as u16,
                    device: (id >> 16) as u16,
                    class: (class >> 24) as u8,
                    subclass: (class >> 16) as u8,
                    prog_if: (class >> 8) as u8,
                    header_type: config.read8(address, HEADER_TYPE) & 0x7F,
                });
            }
        }
    }
    found
}
```

`&mut impl ConfigSpace` means "a mutable borrow of some type that implements `ConfigSpace`"; it is shorthand for a generic parameter. A read of vendor `0xFFFF` means nothing answered.

**Sizing a BAR**, with decoding switched off so the device never answers at the all-ones address:

`kernel/kernel64/src/pci.rs:162-217`
```rust
/// BAR `index` (0-5) of an ordinary device (header type 0): None if it
/// is unused. A 64-bit memory BAR takes two slots; `index` must be the
/// first.
///
/// The size is found the standard way: write all ones, read back which
/// bits stuck - the device hard-wires the low bits of its size to zero -
/// and put the original back. Decoding is off meanwhile, so the device
/// never answers at the all-ones address.
pub fn bar(config: &mut impl ConfigSpace, address: Address, index: u8) -> Option<Bar> {
    if index > 5 {
        return None;
    }
    let offset = BAR0 + 4 * index;
    let saved_command = command(config, address);
    set_command(config, address, saved_command & !(COMMAND_IO | COMMAND_MEMORY));

    let probe = |config: &mut dyn FnMut(u8, Option<u32>) -> u32, offset: u8| {
        let original = config(offset, None);
        config(offset, Some(u32::MAX));
        let mask = config(offset, None);
        config(offset, Some(original));
        (original, mask)
    };
    // ...
    let (original, mask) = probe(&mut access, offset);
    let result = if mask == 0 {
        None
    } else if original & 1 == 1 {
        // I/O: bits 1:0 are flags; ports are 16-bit, whatever the BAR.
        let size = (!(mask & !0x3) & 0xFFFF).wrapping_add(1);
        Some(Bar::Io { base: original & !0x3, size })
    } else {
        // ...
    };
    set_command(config, address, saved_command);
    result.filter(|bar| !matches!(bar, Bar::Io { size: 0, .. } | Bar::Memory { size: 0, .. }))
}
```

`probe` is a **closure** (an unnamed function that can use variables around it). `!(mask) + 1` is the two's-complement trick: if the mask read back is `0xFFFF_F000`, its inverse plus one is `0x1000`, 4 KiB. `wrapping_add` adds without the overflow check Rust would otherwise do in debug builds.

The kernel sizes every BAR **once, at boot**, before any driver runs (`kernel/kernel64/src/devices.rs:55-58`): sizing switches decoding off for a moment, which a device in use must never see.

**Capabilities** are a list the *device* supplies, so the kernel walks it with a bound:

`kernel/kernel64/src/pci.rs:571-586`
```rust
/// The capability list: (id, offset) of each. At most 48 entries - the
/// most 192 bytes of capabilities can hold - so a corrupt list that
/// loops cannot hang the kernel.
pub fn capabilities(config: &mut impl ConfigSpace, address: Address) -> Vec<(u8, u8)> {
    let mut list = Vec::new();
    if config.read16(address, STATUS) & STATUS_CAPABILITIES == 0 {
        return list;
    }
    let mut offset = config.read8(address, CAPABILITIES) & 0xFC;
    while offset >= 0x40 && list.len() < 48 {
        let word = config.read32(address, offset);
        list.push((word as u8, offset));
        offset = (word >> 8) as u8 & 0xFC;
    }
    list
}
```

**Without a bus: virtio-mmio on AArch64.** Entry 058 found that QEMU's tree lists 32 virtio places at `0xa000000`-`0xa004000`, 0x200 bytes each, always. The kernel maps the whole stretch once and asks each place what it is. The question is in the `virtio` crate, written to take *a way to read a register* instead of an address:

`virtio/src/lib.rs:181-198`
```rust
    /// Reads what is at one place, through `read` (a register offset in,
    /// its value out). The order matters: nothing but the magic number
    /// may be believed until the magic number is right.
    pub fn identify(read: impl Fn(u32) -> u32) -> Result<Identity, Nothing> {
        let magic = read(MAGIC);
        if magic != MAGIC_VALUE {
            return Err(Nothing::NotVirtio { magic });
        }
        let version = read(VERSION);
        if version != 1 && version != 2 {
            return Err(Nothing::UnknownVersion { version });
        }
        let device = read(DEVICE_ID);
        if device == 0 {
            return Err(Nothing::Empty);
        }
        Ok(Identity { version, device, vendor: read(VENDOR_ID) })
    }
```

`impl Fn(u32) -> u32` is "any function or closure from `u32` to `u32`". In the kernel the closure does a volatile read of device memory; in a host test it indexes an array. `Result<Identity, Nothing>` is Rust's way to return either a value (`Ok`) or an error (`Err`); here the error type has three meaningful cases, and `Empty` is the normal one. A host test hands `identify` a reader that panics if asked for anything past register 0 when the magic is wrong: that proves nothing else is believed first.

**PCI Express on AArch64.** Later (K167, and K207 in entry 346) the AArch64 kernel also drives the `virt` machine's PCI Express bridge. QEMU started with `-kernel` has no firmware, so the kernel does the firmware's work itself: `pci::assign_bridges` gives every bridge its bus numbers depth first, sizes each bridge's memory window (a power of two, at least 1 MiB) from what is behind it, and places the windows largest first. I/O BARs, which AArch64 cannot reach with instructions, get a 4 KiB page of ports each inside the host bridge's I/O window, and a driver's ports are mapped into its address space as memory. The boot log line is:

```
[pci] PCI Express: configuration space at 0x4010000000, bus 0; 3 bridges numbered, buses 0 to 3, 1 BAR behind them placed; ...
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Scan | All 256 buses, brute force (on the PC) | Following bridges: more code; brute force is "only a few thousand reads, once, at boot" (`pci.rs` comment) |
| Where PCI logic lives | The kernel's library, over a `ConfigSpace` trait, host-tested against a simulated bus | Direct port access everywhere: untestable off the machine |
| Where `identify` lives | The `virtio` crate, taking a reader closure (entry 058) | The kernel, reading pointers: untestable off the machine |
| Mapping the 32 virtio places | One mapping for the whole stretch (four pages) | One mapping per place: "thirty-two pieces of address space for four pages" (entry 058) |
| A place that is not virtio | Reported and skipped | A panic: "a wrong tree should cost one device, not the boot" (entry 058) |
| Bridges on AArch64 | Numbered and given windows by the kernel (entry 346) | Leaving them shut: most real machines put their devices behind root ports, and nothing behind a shut bridge answers |

### See it work

On TheTaaJ, `make run64` (a PC under QEMU): the kernel's log lists every function it found, then says how many it handed on, for example:

```
[pci] 00:04.0 1af4:1001 class 01.00.00
[pci] N of N functions handed to init, each with a handle to ask for its BARs, interrupt and DMA memory
```

On AArch64 (from entry 058's testing note), `make run-aarch64` with no devices prints:

```
[virtio] 32 places at 0xa000000 - 0xa004000: 0 with a device, 32 empty
```

On the host, the PCI library's tests run in `make kernel64-test`; the bridge tests are `bridges_are_numbered_and_given_windows_with_their_devices_inside` and `io_bars_behind_bridges_get_a_page_each_in_the_bridges_io_windows` in `pci.rs`. `make aarch64-pci-test` boots AArch64 machines with AHCI behind a root port and NVMe behind a switch behind a root port, and drives the system's disk on each.

### Read more

- [014 The Disk: PCI, MSI-X, DMA Memory and a virtio Block Driver in User Space](../docs/journal/014-the-disk.md)
- [058 Devices without a bus](../docs/journal/058-devices-without-a-bus.md)
- [346 PCI on AArch64: bridges, messages through GICv3's ITS, and I/O ports; DMA memory uncached](../docs/journal/346-arch-k207.md)

---

## 3. Handing a device to a program: the device handle

### The idea

In a capability system (see [07-ipc-and-capabilities](07-ipc-and-capabilities.md)) a process can use only what it holds a handle to. So "giving a device to a driver" means creating kernel objects for the device's resources and putting handles to them in the driver's handle table:

- an object for its registers: a range of I/O ports, or a **memory object** over the physical pages of a memory BAR, mapped **uncached** (every access really reaches the device, in order);
- an object for its interrupt, which the driver can wait on;
- a memory object of DMA memory, with its physical address.

The interesting question is *who decides* which BAR, which interrupt kind and how much DMA memory each device needs. If the kernel decides, then the kernel must know every kind of device, and every new driver is a kernel change. If the driver decides, the kernel only needs to check that the request is safe.

### An analogy

A hire shop that rents out tools. The old way: the shop owner decides what each customer gets ("you look like a plumber, here is a wrench"). The new way: each customer gets a membership card for one workbench, and asks at the counter for what that bench has: "the drill from drawer 5, please". The counter checks the card and the drawer, and hands over the drill, but never the master key to the shop.

Where it stops being accurate: some things on the bench are never handed over, however politely asked: the bench's own wiring (the PCI command register, the MSI-X table). The counter does those itself.

### How TheTaaJ does it

Since entry 171 (K75), the kernel hands **every** PCI function and every occupied virtio place to `init` in the same way: a description (where it is, vendor, device, class) and a **device handle** (`Object::Device`). The kernel's comment states the rule:

`kernel/kernel64/src/device.rs:5-19`
```rust
//! The kernel hands every device it finds - each PCI function
//! (devices.rs), each occupied virtio place in memory (mmio_devices.rs)
//! - to init the same way: a description, and one of these. It knows no
//! kind of device: not which BAR a controller's registers are in, not
//! which kind of interrupt suits it, not how much DMA memory its driver
//! wants. The driver asks for those, and init for the DMA memory, which
//! it keeps across the driver's restarts. A new driver is a new
//! program and a row in init's table, and no change here.
//!
//! What stays the kernel's is what would let a driver reach past its
//! own device: the PCI command register and BARs (where the device
//! decodes, whether it may DMA), the MSI and MSI-X structures (an
//! interrupt message is a memory write the device makes), and which
//! physical memory is the device's to DMA to. Each is set up here, on
//! request, the same way for every device.
```

The holder asks through one system call, `DEVICE`, whose operations are in `abi::device`: `CONFIG_READ` (1), `BAR` (2), `INTERRUPT` (3), `DMA` (4), `BUS_MASTER` (5), `COHERENT` (6), `DMA_MAP` (7). The kernel's side:

`kernel/kernel64/src/device.rs:287-320`
```rust
/// call::DEVICE.
pub fn call(handle: u64, which: u64, argument: u64, out: u64) -> Result<u64, Error> {
    let process = crate::process::current().ok_or(Error::InvalidHandle)?;
    let device = match process.handles.lock().get(handle, Rights(0))? {
        Object::Device(device) => Arc::clone(device),
        _ => return Err(Error::WrongType),
    };
    // ...
    let insert = |object: Object| process.handles.lock().insert(object, Rights::ALL);
    match which {
        op::CONFIG_READ => config_read(&device, argument),
        op::BAR => {
            let (object, bar) = bar(&device, argument)?;
            crate::process::copy_to_user(out, &bar.to_bytes())?;
            insert(object)
        }
        op::INTERRUPT => {
            // The kind, and which of its entries (K79).
            let (kind, index) = (argument & 0xFFFF, (argument >> 16) as u16);
            if argument >> 32 != 0 {
                return Err(Error::InvalidArgument);
            }
            let line = device.interrupt(kind, index, || new_interrupt(&device, kind, index))?;
            insert(Object::Interrupt(line))
        }
        op::DMA => {
            crate::process::check_writable(out, 8)?;
            let (memory, physical) = device.dma(argument)?;
            crate::process::copy_to_user(out, &physical.to_le_bytes())?;
            insert(Object::Memory(Arc::new(memory)))
        }
        op::BUS_MASTER => insert(Object::BusMaster(bus_master(&device))),
        // ...
```

Rust notes: `?` after an expression that returns a `Result` means "if this is an error, return that error from the whole function now". `Arc` is an atomically reference-counted pointer: `Arc::clone` makes one more owner of the same `Device`, so the device lives as long as anyone holds it.

**The BAR, cut short of the MSI-X table.** One subtle rule protects the whole of memory. An MSI-X table entry (section 4) is "write this value to this address". A driver that could edit the table could make its device write *anywhere*. NVMe and xHCI controllers often put the table inside the same BAR as their registers. So the kernel hands out the BAR only up to the first MSI-X structure in it, in whole pages:

`kernel/kernel64/src/devices.rs:371-397`
```rust
        Bar::Memory { base, mut size, .. } => {
            if base == 0 || size > BAR_MAX {
                return Err(Error::InvalidArgument);
            }
            // An MSI-X table in this BAR (NVMe controllers often put it
            // after the doorbells) is the kernel's: a driver that could
            // write it could make the device write any memory it likes
            // - an interrupt message is a memory write. So the driver
            // gets the BAR up to the first MSI-X structure in it, whole
            // pages only (the page is what a mapping protects) - unless
            // the device's interrupt is MSI, given before: MSI-X then
            // stays off for good, and its table is inert (writing it
            // makes no interrupt and no memory write). An xHCI
            // controller's table is usually among its registers.
            let msi_for_good = device.interrupt_kind() == Some(op::MSI);
            if let Some(start) = pci::msix(&mut config, address).and_then(|msix| msix.first_in(n as u8)).filter(|_| !msi_for_good) {
                // Whole pages of the kernel's size: the mapping is.
                size = size.min(u64::from(start) & !(kernel64::memory::addr::PAGE_SIZE - 1));
            }
            if size == 0 {
                return Err(Error::AccessDenied); // all of it the kernel's
            }
            // Device registers: never cached - every read must reach
            // the device, every write leave at once and in order.
            let memory = MemoryObject::device(base, size, Flags::NO_CACHE | Flags::WRITE_THROUGH);
            (Object::Memory(Arc::new(memory)), BarInfo { base, size, io: false })
        }
```

`and_then` and `filter` chain operations on an `Option` (a value that is `Some(x)` or `None`): "where the MSI-X table starts, if it is in this BAR, *and* if MSI-X is in use". On QEMU's NVMe controller the table starts at `0x2000`, and the driver gets exactly `0x2000` bytes (entry 085).

**The driver's side** is one helper that every PCI driver calls. It tries the interrupt kinds the driver prefers, in order, then the BAR, then bus mastering, and logs what it got:

`user/src/device.rs:242-273`
```rust
/// A PCI driver's start: the first of `kinds` of interrupt the device
/// has (none, if it has none of them: the driver polls), then BAR `n` -
/// in that order, since a device whose interrupt is MSI gets its whole
/// BAR, MSI-X table and all (abi::device::BAR). Fills `info` as the
/// kernel used to, and says on the log what the driver was given, under
/// its `name`. The registers' handle, and the interrupt's.
pub fn claim_pci(handle: Handle, info: &mut PciDeviceInfo, n: u64, kinds: &[u64], name: &str) -> Result<(Handle, Option<Handle>), Error> {
    let mut interrupt = None;
    for &kind in kinds {
        match self::interrupt(handle, kind) {
            Ok(line) => {
                info.msix = kind == op::MSIX;
                info.msi = kind == op::MSI;
                interrupt = Some(line);
                break;
            }
            Err(Error::NotFound) => continue,
            Err(error) => return Err(error),
        }
    }
    let (registers, bar) = self::bar(handle, n)?;
    // DMA, for as long as this driver runs: the handle is never closed,
    // so it closes when the driver ends, and the kernel switches its
    // device's bus mastering off then (K77).
    self::bus_master(handle)?;
    if bar.io {
        info.io_base = bar.base as u16;
        info.io_size = bar.size as u16;
    } else {
        info.registers = bar.base;
        info.registers_size = bar.size;
    }
```

Each driver's choice is one line. From the calls in `user/src/bin`: `ahci` asks BAR 5, MSI-X then MSI; `nvme` BAR 0, MSI-X then MSI; `usb` BAR 0, MSI then MSI-X; `e1000` BAR 0, MSI only; `blk` and `nic` MSI-X; `audio` and `edu` no interrupt at all (they poll).

The log line it prints looks like this (from entry 171):

```
[ahci] 00:1f.2 8086:2922: registers 0xfebd5000+0x1000 (BAR 5), 132 KiB DMA at 0x..., MSI
```

**One interrupt per device, for good.** A device keeps the lines it was given across driver restarts. Entry 171's bug 2 shows why the error code matters: `ahci` tries MSI-X, then MSI. On QEMU it gets MSI. A restarted `ahci` asked for MSI-X again, the kernel said `InvalidArgument` (it already had MSI), and that stopped the trying. The kernel now answers `NotFound`, "this device has no interrupt of that kind", which is true from then on, and the driver goes on to MSI:

`kernel/kernel64/src/device.rs:210-228`
```rust
    /// The device's interrupt `index` of `kind`: the one it has, or a
    /// new one from `make` if it has none yet.
    fn interrupt(&self, kind: u64, index: u16, make: impl FnOnce() -> Result<&'static InterruptLine, Error>) -> Result<&'static InterruptLine, Error> {
        let mut given = self.interrupts.lock();
        if let Some(&(_, _, line)) = given.iter().find(|&&(had, n, _)| had == kind && n == index) {
            return Ok(line);
        }
        // It has interrupts, for good, of another kind: none of this
        // one. NotFound, as for a device without it - so that a
        // restarted driver trying its kinds in order (MSI-X, then MSI)
        // comes to the one it had (TheTaaJ entry 171, bug 2).
        if given.first().is_some_and(|&(had, _, _)| had != kind) {
            return Err(Error::NotFound);
        }
        given.try_reserve(1).map_err(|_| Error::OutOfMemory)?;
        let line = make()?;
        given.push((kind, index, line));
        Ok(line)
    }
```

`&'static InterruptLine` is a reference that is valid for the whole run of the kernel: interrupt lines live in a static array and are never freed.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who chooses the BAR and interrupt kind | The driver, through its device handle (entry 171) | The kernel's per-device `Kind`: every new driver was a kernel change, against Era 15's goal "the kernel holds no list of device kinds or vendors" |
| Who chooses DMA size | `init` (now the `devices` table, section 12), kept across restarts | The kernel's `*_DMA_PAGES` constants: device knowledge in the kernel |
| MSI-X table in a BAR | Kernel keeps it: the BAR is handed out only up to the table (entry 085) | The whole BAR: "a driver that could edit the table could make the device write anywhere" |
| Config-space writes by drivers | Not offered | No driver needs them; the kernel must keep the BARs, command register and MSI structures (entry 171, "still missing") |
| Telling PCI and MMIO descriptions apart | By length (`PciDeviceInfo` is 48 bytes, `MmioDeviceInfo` 37) | A tag byte: "the PC's message format would change for nothing" (entry 059) |

### See it work

`make boot64-test ahci64-test nvme64-test usb64-test e1000-64-test aarch64-test` (entry 171's testing note) checks, in the logs:

- `[pci] N of N functions handed to init`: every function has a device handle;
- `[ahci] ... (BAR 5), 132 KiB DMA ..., MSI`: the driver's own choice;
- `[nvme] ... +0x2000 (BAR 0) ... MSI-X`: the BAR cut short of the MSI-X table (older journals show 132 KiB; the DMA size has grown since, see section 9).

### Read more

- [171 Every device handed out the same way](../docs/journal/171-devices-alike.md)
- [085 NVMe disks](../docs/journal/085-nvme-disks.md) (the MSI-X cut)
- [084 SATA disks](../docs/journal/084-sata-disks.md) (the first memory BAR and MSI)

---

## 4. Interrupts as messages: MSI and MSI-X, and wired lines

### The idea

The old way for a device to interrupt is a **wire** (an **interrupt pin**, called INTx on PCI). The pin is connected through the chipset to an input of the **I/O APIC** (the PC's interrupt router; see [03-x86_64-cpu](03-x86_64-cpu.md)). Problems:

- several devices may share one wire;
- which I/O APIC input a pin reaches is written in the ACPI tables as **AML** byte code (the `_PRT` method), which needs an interpreter to read;
- PCI pins are **level-triggered**: the wire stays active ("asserted") until the driver has dealt with the device. An **edge-triggered** line, by contrast, signals once, at the moment it rises.

**MSI (Message Signalled Interrupts)** replaces the wire with a memory write. The device is told an address and a data value. To interrupt, it writes that value to that address. On x86 the address is in the local APIC's window, `0xFEE0_0000`, with the target CPU's APIC id in bits 12-19, and the data holds the **vector** (the number of the interrupt handler to run). MSI is set up in configuration space itself: one address, one data word, at most 32 messages that differ only in their low data bits.

**MSI-X** is the extended form: a **table** in one of the device's BARs, with up to 2048 entries, each its own address, data and mask bit. A device with several queues can have one interrupt per queue, each to a different CPU.

Both are **edge-like**: each message is one event. Nothing has to be acknowledged at an interrupt controller to stop a storm.

### An analogy

A pin interrupt is a doorbell wire shared by several flats: when it rings you don't know who rang, and it keeps ringing until someone answers the door. MSI is a text message: it names the sender, it arrives once, and you read it when you have time.

Where it stops being accurate: a text message can be sent to any phone number. An MSI is a memory write, and if a driver could choose the address, the device would write wherever it was told. That is why the kernel, not the driver, writes MSI and MSI-X addresses.

### How TheTaaJ does it

**An interrupt is a counter that a driver waits on.** The kernel's handler for a device does almost nothing: it counts and wakes the waiting driver.

`kernel/kernel64/src/interrupts.rs:120-207`
```rust
/// A device's interrupt, as a kernel object a driver holds a handle to.
///
/// The handler only counts; the driver waits for the count to become
/// non-zero, then talks to its device. The count is what makes this
/// race-free: an interrupt that arrives while the driver is still busy
/// with the last one is not lost - the next wait returns at once.
///
/// This suits edge-triggered lines, where one interrupt is one event:
/// the ISA keyboard's, and every MSI-X message. A level-triggered line
/// (a PCI device's legacy pin) keeps interrupting until the device is
/// serviced, so it would need masking here and unmasking by the
/// driver's acknowledgement - which is why PCI devices get MSI-X.
///
/// For a line that does need it there is `source`: the interrupt
/// controller's number for the line, or 0. When one is set, the
/// handler switches the line off at the controller before it counts
/// (`source_fired`), and the line is switched on again only when its
/// driver comes back to wait with nothing pending - by which time the
/// driver has dealt with the device. The interrupt cannot arrive a second time while the
/// first is being handled in a program, whichever way the wire is
/// read, and the kernel needs to know nothing about the device.
pub struct InterruptLine {
    pending: AtomicU64,
    waiters: WaitQueue,
    source: AtomicU32,
}
// ...
    /// From the interrupt handler.
    pub fn fire(&self) {
        self.pending.fetch_add(1, Ordering::Relaxed);
        self.waiters.wake_all();
    }

    /// Waits until the line has fired; returns how many times it did
    /// since the last wait. None if the wait was cut short: the
    /// waiting process is being killed.
    pub fn wait(&self) -> Option<u64> {
        loop {
            // About to sleep until the line fires: it must be able to.
            // If the device has been asking meanwhile, it fires at once.
            if self.pending.load(Ordering::Relaxed) == 0 {
                self.rearm();
            }
            if !self.waiters.wait_while(|| self.pending.load(Ordering::Relaxed) == 0) {
                return None;
            }
            let count = self.pending.swap(0, Ordering::Relaxed);
            if count > 0 {
                return Some(count); // else another holder took it; wait again
            }
        }
    }
}
```

`AtomicU64` is a 64-bit integer that several CPUs can update at the same time without a lock; `fetch_add` and `swap` are single indivisible operations. `Ordering::Relaxed` says only that the operation itself is atomic, with no promise about the order of other memory accesses around it (that is enough for a counter).

**Setting up MSI-X** for entry `index`: the kernel gets a fresh line and a (address, data) pair from the interrupt controller for CPU `index`, writes the table entry with volatile stores, and turns MSI-X on.

`kernel/kernel64/src/devices.rs:249-285`
```rust
/// Points the device's MSI-X message `index` at a new device line,
/// raised on CPU `index` (K79), and turns MSI-X on. None if it has no
/// MSI-X, no such entry, or no line is left.
fn msix_to_new_line(config: &mut Config, address: Address, index: u16) -> Option<&'static interrupts::InterruptLine> {
    let msix = pci::msix(config, address)?;
    if index >= msix.entries {
        return None;
    }
    let entry = u64::from(index) * pci::MSIX_ENTRY_SIZE;
    let table_bar = BARS.lock().iter().find(|(at, _)| *at == address).and_then(|(_, bars)| bars[usize::from(msix.table_bar)]);
    let Some(Bar::Memory { base, size, .. }) = table_bar else {
        return None;
    };
    if u64::from(msix.table_offset) + entry + pci::MSIX_ENTRY_SIZE > size {
        return None;
    }
    let (line, message_address, message_data) = crate::arch::interrupt_controller().message(usize::from(index), address.requester())?;

    // The table: in the BAR's memory, device registers, uncached.
    let table = mm::map_mmio(base + u64::from(msix.table_offset) + entry, pci::MSIX_ENTRY_SIZE) as *mut u32;
    // SAFETY: entry `index` of the table, just mapped; volatile, as for
    // any device register. The vector control word last: it unmasks.
    // (Turning MSI-X on again for a second entry changes nothing.)
    unsafe {
        table.write_volatile(message_address as u32);
        table.add(1).write_volatile((message_address >> 32) as u32);
        table.add(2).write_volatile(message_data);
        table.add(3).write_volatile(0);
    }
    pci::enable_msix(config, address, &msix);
    if index > 0 {
        // The more entries (K79) said once each, with where their
        // message goes: on the PC, 0xFEE0_0000 | the CPU's APIC id << 12.
        kprintln!("[pci] {address}: MSI-X entry {index}, a line of its own, message to {message_address:#x}");
    }
    Some(line)
}
```

Three Rust features at once here:

- `let Some(...) = ... else { return None; };` is **let-else**: take the value apart if it matches the pattern, otherwise run the `else` block, which must leave the function.
- `unsafe { ... }` marks code the compiler cannot check: writing through a raw pointer (`*mut u32`). The project's rule is that every `unsafe` block has a `// SAFETY:` comment saying why it is correct (checked by `make unsafe-check`).
- `write_volatile` tells the compiler that this store must happen, exactly once, in this order. Normally a compiler may merge, delay or remove stores to memory that "nobody reads"; a device register is read by the device, which the compiler cannot see.

The address and data come from one formula on the PC:

`kernel/kernel64/src/pci.rs:791-796`
```rust
/// The message that raises `vector` on the CPU whose local APIC id is
/// `apic`: an address in the APIC's 0xFEE window naming the CPU, and
/// data naming the vector (fixed delivery, edge).
pub fn msi_message(apic: u8, vector: u8) -> (u64, u32) {
    (0xFEE0_0000 | u64::from(apic) << 12, u32::from(vector))
}
```

There are 48 device lines (vectors `0x30` to `0x60`) since K79 (entry 317), which gave the NVMe driver up to four queues, each with its own MSI-X entry on its own CPU:

```
[pci] 00:04.0: MSI-X entry 1, a line of its own, message to 0xfee01000
```

**MSI** is used when MSI-X is absent: SATA controllers usually have only MSI, and so does an Intel 82574L in the mode TheTaaJ uses (section 10). `pci::enable_msi` (`kernel/kernel64/src/pci.rs:601-624`) writes the address and data into configuration space and enables one message.

**Wired lines, and the storm they cause.** On AArch64 a virtio-mmio device has a wire to the **GIC** (the ARM interrupt controller), and it behaves as level-triggered: it stays raised until the driver writes "seen" to its `INTERRUPT_ACK` register. With the driver in user space, entry 059 drew the problem:

```
device raises the line
  → CPU takes the interrupt, kernel handler runs
  → handler wakes the driver (a thread, not running yet)
  → handler returns
  → the line is still raised: the driver has not run, so nobody has told the device
  → CPU takes the interrupt again. And again. The driver never runs.
```

The kernel cannot acknowledge the device: it knows nothing about virtio. What it can do without knowing the device is **switch the line off at the interrupt controller**, and switch it on again when the driver comes back to wait:

`kernel/kernel64/src/arch/aarch64/mod.rs:468-477`
```rust
        } else if gic::has_shared(id) && {
            // A device's. Off first, then counted: its driver is a
            // program, which will not have dealt with the device by
            // the time this returns, and a line still raised would
            // interrupt again at once, for ever. It comes back on
            // when the driver waits again (the controller's `rearm`).
            gic::disable(id);
            crate::interrupts::source_fired(id)
        } {
            DEVICE_INTERRUPTS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
```

The re-enable is inside `InterruptLine::wait` (`rearm`, above), so "a driver cannot forget to re-enable: asking for the next interrupt *is* re-enabling" (entry 059). The x86 kernel gained the same for its first wired lines in entry 264: the ACPI power button's SCI is a level-triggered ISA line, masked at the I/O APIC in the handler and unmasked by `rearm`.

**The order inside the driver** matters too. After an interrupt the driver tells the device "seen" *first*, then looks for finished work:

`user/src/bin/blk.rs:124-144`
```rust
    /// After an interrupt: tells the device it was seen.
    ///
    /// With MSI-X (the PC) an interrupt is a message, sent once, and
    /// there is nothing to answer. A memory-mapped device raises a line
    /// and holds it up until told which of its reasons were seen. The
    /// order matters to the caller: this first, and only then a look
    /// at the queue - a request that finishes after the look raises
    /// the line again, one that finished before is found by the look.
    /// The other way round, one could finish between the two and never
    /// be noticed.
    fn interrupt_seen(self) {
        match self {
            Transport::Ports(_) => {}
            Transport::Notify(_) => {}
            // SAFETY: the two interrupt registers.
            Transport::Memory(registers) => unsafe {
                let why = Transport::read(registers, mmio::INTERRUPT_STATUS);
                Transport::write(registers, mmio::INTERRUPT_ACK, why);
            },
        }
    }
```

The AHCI driver follows the same rule with its interrupt status register (section 9).

**Messages on AArch64.** On a GICv2 machine, PCI devices' messages go to a "v2m" frame. A GICv3 machine has instead an **ITS** (Interrupt Translation Service): the device writes an event number, and the ITS looks up (device, event) in tables in memory and raises an **LPI**, an interrupt numbered from 8192. Entry 346 built the ITS set-up: device and collection tables, a command queue, the LPI configuration and pending tables, and the commands MAPD, MAPC, MAPTI, INV, INVALL and SYNC. An LPI is not switched off when it fires, since a message cannot keep interrupting. The boot log says `[irq] ITS at 0x8080000: device messages raise LPIs 8192 to 16383`.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| PCI interrupts | MSI-X or MSI, set up by the kernel | Pin interrupts: they need routing through ACPI's AML (`_PRT`), "which the kernel does not read" (entry 084) |
| Who quiets a raised line | The kernel switches it off at the controller until the driver waits again (entry 059) | The kernel acknowledging the device: "it would have to know virtio". A separate re-enable system call: "a driver could forget it" |
| Where the re-enable happens | Inside `interrupt_wait` | On return to user mode: "the driver has not touched the device yet" (entry 059) |
| Edge or level on AArch64 | What the device tree says | Always level or always edge: each contradicts some machine's description (entry 059) |
| A driver that has no interrupt | Polls every tick (10 ms), or waits on its line with a one-tick deadline | Hanging on a lost interrupt: "even a lost interrupt costs 10 ms, not a hang" (entry 084) |
| Several MSI messages | MSI: one message only. MSI-X: an entry per queue, each to its own CPU (entry 317) | MSI's several messages "share one address and differ in their low data bits, all to one CPU: not worth having" (`devices.rs` comment) |

### See it work

- `make nvme64-test`: the log has `8 at once in 4 queue(s)` and `[pci] ...: MSI-X entry N, a line of its own, message to 0xfee0N000` (entry 317).
- `make aarch64-test` includes a `disk-level` boot whose device tree was edited to say the disk's line is level-triggered: there, switching the line off is "the only thing between the kernel and an endless interrupt" (entry 059). The self-test also checks that the device interrupted at least 20 times per run, so the driver was waiting, not polling.
- `make aarch64-its-test`: the same machines as `aarch64-pci-test` on a GICv3; every driver's messages go through the ITS, and no message may be refused.

### Read more

- [014 The Disk](../docs/journal/014-the-disk.md) (MSI-X)
- [059 One driver, two machines](../docs/journal/059-one-driver-two-machines.md) (wired lines)
- [084 SATA disks](../docs/journal/084-sata-disks.md) (MSI)
- [264 The power button](../docs/journal/264-devices-acpi.md) (x86 wired lines)
- [317 The serial port's own interrupt, a queue per CPU, and an IOMMU](../docs/journal/317-devices-irq-dma.md) (several MSI-X vectors)
- [346 PCI on AArch64](../docs/journal/346-arch-k207.md) (the ITS)

---

## 5. DMA and DMA memory

### The idea

With **DMA** the device reads and writes main memory itself. The driver writes a description of the work ("read 8 sectors into the buffer at physical address X") into memory, tells the device where that description is, and the device does the rest. The CPU is free meanwhile.

DMA memory has two needs that ordinary program memory does not:

1. **A known physical address.** The device does not use the CPU's page tables (unless an IOMMU sits in between, section 7). It needs real RAM addresses. A normal process does not know, and should not need to know, where its pages physically are.
2. **Physical contiguity**, usually. A simple device is given one address and a length, so the pages must be next to each other in RAM. (Some devices accept a list of pages: NVMe's PRP lists, AHCI's PRD tables. TheTaaJ still gives each device one contiguous region, which keeps those lists simple.)

There are two more subtleties.

**Shared memory without a lock.** The driver and the device are like two threads sharing memory with no lock between them. The *order* of writes matters: the driver must fill a descriptor completely *before* it publishes the descriptor's index, or the device may read half a descriptor. Both the compiler and the CPU may reorder memory accesses, so the driver uses **volatile** accesses (the compiler may not remove or reorder them) and **memory fences** (`fence(SeqCst)`: no memory access may move across this point, for the CPU either).

**Cache coherency.** CPUs keep copies of memory in caches. On a PC every device "sees" the caches: a device read gets the newest value even if it is only in a CPU cache. On many ARM and RISC-V boards devices are **non-coherent**: a device can read stale memory that the CPU's write has not reached yet, or the CPU can read a stale cached copy of memory the device has since written. Software must then either **clean and invalidate** cache lines around each transfer, or map the memory **uncached**.

### An analogy

DMA is leaving a parcel in a locker and texting the courier the locker number. The courier never comes into your house; he only opens that locker. But he will open any locker number you send him (that is the IOMMU's problem), and you must close the locker door properly before you send the text (that is the fence).

Where it stops being accurate: lockers are separate boxes. DMA memory is often shared at a finer grain: in an e1000 descriptor ring, four 16-byte descriptors share one 64-byte cache line, and the CPU and the card each write their own neighbours in it at the same time.

### How TheTaaJ does it

DMA memory is asked for through the device handle (`abi::device::DMA`), by `init`, which keeps it across the driver's restarts and hands the same memory to the next driver. The kernel's side:

`kernel/kernel64/src/device.rs:154-181`
```rust
    /// Contiguous memory for it to DMA to, and where it is - mapped for
    /// it, one to one, in the IOMMU if there is one (K27).
    fn dma(&self, pages: u64) -> Result<(MemoryObject, u64), Error> {
        if pages == 0 || pages > op::DMA_PAGES_MAX {
            return Err(Error::InvalidArgument);
        }
        let before = self.dma_pages.fetch_add(pages, Ordering::AcqRel);
        if before + pages > op::DMA_PAGES_MAX {
            self.dma_pages.fetch_sub(pages, Ordering::AcqRel);
            return Err(Error::InvalidArgument);
        }
        let (mut memory, physical) = MemoryObject::contiguous(pages).ok_or_else(|| {
            self.dma_pages.fetch_sub(pages, Ordering::AcqRel);
            Error::OutOfMemory
        })?;
        if !self.coherent {
            uncached_for_device(&mut memory, physical, pages);
        }
        // (On the PC every device is a PCI function.)
        #[cfg(target_arch = "x86_64")]
        {
            let Bus::Pci(address) = self.bus;
            if !crate::iommu::map_own(address, physical, pages) {
                kprintln!("[iommu] {address}: its DMA memory could not be mapped for it");
            }
        }
        Ok((memory, physical))
    }
```

Notes:

- `DMA_PAGES_MAX` is 512 pages (2 MiB) per device, in `abi::device`. The GPU's framebuffer uses all of it, which is why the virtio GPU's screen is 800x600 (section 14).
- `MemoryObject::contiguous` asks the frame allocator for adjacent frames; it was added for the first disk (entry 014).
- `#[cfg(target_arch = "x86_64")]` compiles the block only for the PC. Rust's `cfg` attributes remove code entirely for other targets.
- The physical address is copied to the caller with `to_le_bytes()`: in little-endian order, whatever the CPU (section 17).

**Volatile and fences in the drivers.** The virtio queue publishes a request only after everything it names is in memory:

`virtio/src/lib.rs:1042-1061`
```rust
        // Into the available ring - and only then make it visible by
        // moving the index: the device may look the moment it moves.
        let slot = self.layout.available + 4 + 2 * (self.next_available % self.layout.size) as usize;
        self.write16(slot, head);
        self.next_available = self.next_available.wrapping_add(1);
        fence(Ordering::SeqCst);
        // A device that does not see the caches (K164): what it will read
        // written back - the buffers, the descriptors and the ring entry -
        // before the index tells it to; and the buffers it will write
        // forgotten, so that no line the CPU held lands on them later.
        if let Some((_, sync)) = self.sync {
            for buffer in buffers {
                sync(buffer.physical, buffer.length, !buffer.device_writes);
            }
            self.sync_rings(0, self.layout.available + 4 + 2 * self.layout.size as usize, true);
        }
        self.write16(self.layout.available + 2, self.next_available);
        fence(Ordering::SeqCst);
        self.sync_rings(self.layout.available + 2, 2, true);
        Some(head)
```

**Non-coherent devices on AArch64.** First (K164) the virtio queue learned to call a "sync" function around each request, as above: `dc cvac` (clean: write the line back) before the device reads, `dc civac` (clean and invalidate) around its writing. That works because each virtio ring entry belongs wholly to one side for a whole request. The other drivers' structures share cache lines between what the CPU writes and what the device writes, so entry 346 (K206) took another way: the kernel maps their DMA memory **uncached**.

`kernel/kernel64/src/device.rs:326-360`
```rust
/// DMA memory for a device that does not see the CPUs' caches (K206):
/// every mapping of it - its driver's, and any other process's it is
/// handed to - is ordinary memory that is not cached (AArch64's memory
/// kind 2, what `WRITE_THROUGH` maps to there), so what the CPU writes
/// reaches memory and what it reads comes from memory, with no syncs.
///
/// Why not syncs around each transfer, as virtio's queues do (K164):
/// a sync works on whole cache lines, and the drivers' structures share
/// lines between what the CPU writes and what the device writes - four
/// 16-byte e1000 descriptors to a 64-byte line, the CPU handing one
/// back while the card writes its neighbour. Writing back that line
/// (`dc civac`, needed for the CPU's half) would put the neighbour's
/// old bytes over the card's. Uncached memory has no lines to write
/// back. It is what Linux's `dma_alloc_coherent` gives a device like
/// this on arm64. Copies through it are slower; no board here needs it
/// yet, and correctness comes first.
///
/// The frames were just zeroed through the kernel's direct map, which
/// is cached: those zeros are written back and the lines forgotten
/// now, or a dirty line could be written back later, over what the
/// device wrote. Nothing of the kernel's writes the memory through the
/// direct map after this (`DMA_SYNC` only cleans and forgets lines).
///
/// Never on the PC: every device there sees the caches.
fn uncached_for_device(memory: &mut MemoryObject, physical: u64, pages: u64) {
    memory.cache = kernel64::paging::Flags::WRITE_THROUGH;
    let page = kernel64::memory::addr::PAGE_SIZE;
    for &frame in memory.frames() {
        let virt = kernel64::memory::addr::phys_to_virt(frame).as_u64();
        crate::arch::dma_sync(virt, page, false);
    }
    if DMA_UNCACHED.fetch_add(1, Ordering::Relaxed) == 0 {
        kprintln!("[dma] {pages} pages at {physical:#x} for a device that does not see the caches: mapped uncached (K206)");
    }
}
```

The kernel learns whether a device is coherent from the device tree (`dma-coherent` on the device's node, or on the PCI bridge for every PCI device); a driver can ask with `abi::device::COHERENT`.

**Drivers copy through their DMA memory.** A client's buffer (for example the file service's) is ordinary memory with no known physical address, so the block service copies between it and the driver's DMA buffer:

`user/src/block_service.rs:11-17`
```rust
//! A request for one sector carries its data in the messages. A request
//! for many (READ_MANY, WRITE_MANY) comes with a memory object: the
//! driver maps it, copies between it and its DMA buffer, and unmaps it
//! again before replying. One device request and one copy for 128 KiB,
//! where sector-sized messages would take 256 of each. The device
//! cannot use the client's memory directly: it needs physical
//! addresses, and only DMA memory comes with those.
```

With an IOMMU this copy can go away (section 7, `DMA_MAP`), but the disk drivers do not use that yet.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who asks for DMA memory | `init`, once per device, kept across restarts | The driver: a restarted driver would ask again, and a crash loop would spend the device's budget each time (entry 318 keeps the USB sticks' buffer with `init` for this reason) |
| Contiguity | One physically contiguous region per device | Scatter lists everywhere: more for each driver to get right |
| Non-coherent DMA | Uncached memory for every driver's DMA (K206, entry 346); virtio's syncs kept too | Syncs in each driver: wrong where structures share cache lines between CPU and device (e1000 descriptors, AHCI command headers) |
| Speed on non-coherent boards | Accepted to be slower | Only rings uncached, data buffers cached and synced: "faster, for when a board needs it and it can be measured" (entry 346) |

### See it work

- `make aarch64-noncoherent-test` boots AArch64 machines with a device tree whose PCI bridge has `dma-coherent` taken out. Each must log `[pci] ... devices do NOT see the caches: their DMA memory uncached` and drive its disk (AHCI, NVMe, USB) or card (e1000). QEMU's devices see the caches whatever the tree says, so the test shows the drivers work on uncached memory; it cannot show a stale cache breaking a driver (entry 346).
- The coherent runs (`make aarch64-pci-test`) must print no `[dma]` line at all.

### Read more

- [014 The Disk](../docs/journal/014-the-disk.md) (DMA memory, fences)
- [346 PCI on AArch64 ... DMA memory uncached for devices that do not see the caches](../docs/journal/346-arch-k207.md)

---

## 6. Bus mastering tied to a handle

### The idea

On PCI a device may start memory accesses of its own (DMA) only when its **Bus Master Enable** bit, bit 2 of the command register, is set. With it clear, the device can still answer register accesses, but cannot read or write memory.

A driver that crashes in the middle of setting up a transfer leaves its device pointed at memory. If bus mastering stays on, the device may go on writing there, or start a transfer the dead driver had queued. In a system that restarts drivers, there is a window between "old driver dead" and "new driver has reset the device" in which nothing controls the device.

### An analogy

A forklift with a key. While a driver holds the key the forklift may move; when the last key is handed back, the engine stops, even if the driver walked off in the middle of a lift.

Where it stops being accurate: a forklift with its engine off stays where it is. A device with bus mastering off still holds the old addresses in its registers; the next driver must reset it before switching DMA on again, and every driver in TheTaaJ does that first thing.

### How TheTaaJ does it

Until entry 172 (K77), bus mastering was switched on at the first BAR request and "stayed on until the machine was switched off". Now DMA is on exactly while a **bus-master handle** for the device is open. All handles share one `BusMaster` object; Rust's `Drop` runs when the last one goes away, whatever the way the driver ended.

`kernel/kernel64/src/device.rs:64-108`
```rust
/// While one of these is alive - a driver's handle to it, or a copy -
/// the device may do DMA (K77, TheTaaJ entry 172). Every handle shares
/// one; the last closed, as when its driver ends whatever the way, the
/// kernel switches bus mastering off, and the device can write memory
/// no more until a new driver asks again. Until K77 it stayed on from
/// the first BAR until the machine was switched off.
pub struct BusMaster {
    device: Arc<Device>,
}

impl Drop for BusMaster {
    fn drop(&mut self) {
        // Under the device's lock, which `bus_master` holds while it
        // makes a new one and switches DMA on: a new driver's, made just
        // as the old one's last handle closed, is then either seen here
        // (alive: DMA stays on) or made after (and switches it on again).
        let held = self.device.master.lock();
        if held.strong_count() == 0 {
            switch_bus_master(&self.device, false);
        }
    }
}

/// The device's bus-master object: the one alive, or a new one, with
/// bus mastering switched on.
fn bus_master(device: &Arc<Device>) -> Arc<BusMaster> {
    let mut held = device.master.lock();
    if let Some(alive) = held.upgrade() {
        return alive;
    }
    let made = Arc::new(BusMaster { device: Arc::clone(device) });
    *held = Arc::downgrade(&made);
    switch_bus_master(device, true);
    made
}

fn switch_bus_master(device: &Device, on: bool) {
    match device.bus {
        Bus::Pci(address) => crate::devices::bus_master(address, on),
        // A virtio place in memory has no such switch: its DMA is the
        // driver's queues, which the next driver resets.
        #[cfg(target_arch = "aarch64")]
        Bus::Mmio { .. } => {}
    }
}
```

Rust notes for this snippet:

- `Drop` is a trait with one method, `drop`, that Rust calls automatically when a value goes out of existence. Putting the "switch off" there means no path through the code can forget it.
- The device keeps only a **weak** reference (`Weak<BusMaster>`) to the object. A `Weak` does not keep the object alive; `upgrade()` gives a strong `Arc` if the object still exists, and `None` otherwise. So the device can find the live object, if any, without being the reason it stays alive.
- `strong_count() == 0` inside `drop` checks, under the device's lock, that no newer object was made meanwhile. This closes a race: a new driver asking "just as the old one's last handle is dropped" (entry 172).

Why not tie it to the device handle itself? Because `init` keeps the device handle across restarts: it is the bus-master handle, which only the driver holds, that closes when the driver dies.

The kernel says every switch:

```
[pci] 00:04.0: bus mastering on, for its driver
[pci] 00:04.0: bus mastering off - its driver's last handle for it closed
```

For a USB stick (section 11) the class driver `usbstorage` holds no handle of the controller's. Killing it leaves the xHCI controller's DMA on, as it must, since the keyboard is on the same controller (entry 318, bug 4).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When DMA is on | While a bus-master handle is open | From the first BAR until power-off: a dead driver's device could go on writing (entry 172) |
| Which handle | A separate `BUS_MASTER` object the driver never closes | The device handle: `init` keeps it across restarts, so it never closes when a driver dies |
| Giving DMA up while running | Not offered | A driver could close its handle, but asking again switches it back on: "enough for now" (entry 172) |
| Confining DMA while the driver runs | Not this mechanism's job: the IOMMU's (section 7) | — |

### See it work

`make kill64-test` (section 16) checks in `build/kill64.log.blk` (and `.ahci`, `.nvme`) that `bus mastering off - its driver's last handle for it closed` follows each `[init] blk ended with code -1000`, and `bus mastering on, for its driver` comes before each new driver's start line. For the stick it checks the opposite: the controller's DMA is never switched off.

### Read more

- [172 Bus mastering tied to a handle](../docs/journal/172-bus-master.md)

---

## 7. The IOMMU

### The idea

User-space drivers protect the system from driver **bugs** in the CPU's world: a wild pointer in the driver hits only the driver's own memory. But DMA goes around the CPU's page tables. A driver can write any physical address into a descriptor, and the device will obediently read or write it, including the kernel's memory. Entry 014 wrote this down at the start:

> Until TheTaaJ programs one, user-mode drivers protect against driver *bugs* ... but not against a driver that sets out to attack.

An **IOMMU** (I/O memory management unit; Intel calls theirs **VT-d**, AMD **AMD-Vi**, ARM the **SMMU**) is a page table for devices. Each device (identified by its bus:device.function, its **requester ID**) is put in a **domain** with its own translation tables. Addresses a device uses (**I/O virtual addresses**, or device addresses) are translated through its tables; an access to an address with no mapping is refused and reported as a **fault**. The IOMMU keeps a cache of translations (the **IOTLB**), which must be invalidated after a table changes.

On Intel VT-d the firmware describes the units in an ACPI table called **DMAR**. Each unit has a **root table** (one entry per bus) pointing to **context tables** (one entry per device and function), and each context entry points to that device's **second-level page tables**. The DMAR may also list **RMRRs**, memory the device's own firmware uses and must keep reaching.

### An analogy

Before the IOMMU, the courier from section 5 could open any locker in the building. The IOMMU is a locker attendant with a list for each courier: "courier 00:04.0 may open lockers 12 to 40 only". Any other locker number is refused and written in the log book.

Where it stops being accurate: the attendant can also renumber the lockers. A device may know a page by an address that has nothing to do with its physical one, which is how a program's scattered pages can look like one contiguous run to the device.

### How TheTaaJ does it

Entry 317 (K27) built VT-d support: `kernel64::vtd` (host-tested: the DMAR table, register bits, root, context and second-level entries, fault records, and `Window`, the free runs of a device's addresses), and `kernel/kernel64/src/iommu.rs` for the PC.

`kernel/kernel64/src/iommu.rs:1-31`
```rust
//! The PC's IOMMU, Intel VT-d (K27): each PCI function's DMA confined
//! to the memory the kernel gave it.
//!
//! Without one, a device can write any byte of memory, and its driver -
//! a program in ring 3, which the kernel otherwise confines - can make
//! it: hand it any address as a buffer. K77 switches a device's DMA off
//! when its driver dies; this confines it while the driver runs.
//!
//! How (kernel64::vtd has the hardware's shape): every function the
//! kernel hands out (devices.rs) gets a domain of its own - a context
//! entry and its own second-level page tables, empty. What the device
//! may reach is put in them as it is given out:
//!
//!   - its DMA memory (`Device::dma`, abi::device::DMA), mapped one to
//!     one: the address its driver is told is the physical one, with an
//!     IOMMU or without, so no driver changes;
//!   - memory of the driver's own that it maps for the device (K80,
//!     abi::device::DMA_MAP), at an address of the device's own, taken
//!     from a window, until the mapping's handle is closed;
//!   - what the firmware says the device's own firmware uses (RMRR),
//!     one to one.
//!
//! Everything else the device writes or reads is refused, and the
//! refusal said on the log: the unit raises its fault interrupt
//! (FAULT_VECTOR), and `faults` reads its records.
//!
//! Only machines with one remapping unit (QEMU's `-device intel-iommu`,
//! many PCs) are handled; with more, or none,
//! devices reach all of memory as before, and the boot log says so.
//! (Interrupt remapping, when the unit has it: every message names an
//! entry of the unit's table, and the entry its one requester.)
```

The device's own DMA memory is mapped **one to one** (device address = physical address), so no driver had to change:

`kernel/kernel64/src/iommu.rs:329-342`
```rust
/// Function `address`'s own DMA memory (`Device::dma`): mapped one to
/// one, for good.
pub fn map_own(address: Address, physical: u64, pages: u64) -> bool {
    let mut held = UNIT.lock();
    let Some(unit) = held.as_mut() else { return true };
    let Some(domain) = unit.domains.iter_mut().find(|d| d.address == address) else { return false };
    domain.window.remove(physical, physical + pages * 4096);
    let top = domain.top;
    let mapped = unit.map(top, physical, physical, pages, true);
    if unit.on {
        unit.invalidate();
    }
    mapped
}
```

**DMA into a program's own memory (K80).** With an IOMMU the kernel can also map a driver's own (scattered) pages for its device, at one run of device addresses taken from a window of 16 MiB to 4 GiB. The driver calls `taaj::device::dma_map`, gets a handle and the device address. The mapping lives exactly as long as the handle; when it closes, `Drop` takes the pages out of the device's tables and invalidates the IOTLB before the call returns:

`kernel/kernel64/src/device.rs:224-243`
```rust
/// Memory of a program's mapped for its device (K80): the device reaches
/// it, at `at`, while this is alive - a driver's handle, or a copy. The
/// object is held, so its frames stay its own and stay put; and counted
/// as a writable mapping, so it cannot be sealed meanwhile. Dropped, the
/// mapping goes, and the device's cached translations with it.
pub struct DmaMapping {
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    address: kernel64::pci::Address,
    memory: Arc<MemoryObject>,
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    at: u64,
}

impl Drop for DmaMapping {
    fn drop(&mut self) {
        #[cfg(target_arch = "x86_64")]
        crate::iommu::unmap(self.address, self.at, self.memory.frames().len() as u64);
        self.memory.writable_unmapped();
    }
}
```

`#[cfg_attr(condition, attribute)]` applies an attribute only when the condition holds: here, "this field is unused" is allowed on AArch64, where there is no IOMMU code yet. Without an IOMMU `DMA_MAP` answers `NotFound`, and a driver copies through its DMA memory as before.

**The test driver `edu`.** QEMU has a teaching device, "edu", that can do DMA on request. TheTaaJ has a row for it in the device table (`Kind::Test`) and a small driver that checks: its own DMA memory works through the IOMMU; a page mapped with `DMA_MAP` is read and written by the device; and after the mapping is closed, the device's write is refused.

An honest gap from entry 317's bug 1: QEMU 10's DMAR names each function in the unit's scope instead of saying "all functions", so the first rule ("only a unit for every function") refused QEMU's unit. Now one unit on segment 0 is used whatever its scope; machines with several units (one for the graphics, as on many Intel PCs) are still not handled.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Domains | One per PCI function, empty until memory is given | One shared domain: a device could reach another's memory |
| Address of a device's own DMA memory | One to one, the physical address | New device addresses: every driver would have to change |
| A driver's own pages for its device | `DMA_MAP`, from a 16 MiB-4 GiB window, held while the handle is open (K80) | Always copying: the copy stays for drivers that have not moved yet (blk, nvme, ahci) |
| Interrupts (VT-d) | Interrupt remapping per unit when every unit has it (branch `vtd-ir-2`): every MSI and I/O APIC input through an entry of its unit's table naming its one source (or a conventional-PCI bridge's bus range); compatibility-format messages blocked; `intremap=off` turns it off | Leaving MSIs as they were: a device could raise any vector on any CPU |
| Interrupts (AMD-Vi) | Not remapped yet | — |

### See it work

`make iommu64-test` boots a q35 with QEMU's VT-d, an NVMe disk and the edu device. In the log (entry 317):

```
[iommu] VT-d 1.0 at 0xfed90000: 4-level tables, 65536 domains
[iommu] translation on: each device reaches only the memory given to it
[iommu] refused: 00:04.0 writing 0x1000000 - not writable (reason 0x05)
```

The test's last line, from `kernel/kernel64/scripts/iommu-test.sh`:

```
the IOMMU confined each device: NVMe's disk worked through it, edu reached its own memory and a page mapped for it, and its write after the mapping closed was refused
```

### Read more

- [014 The Disk](../docs/journal/014-the-disk.md) ("An honest hole: no IOMMU")
- [317 The serial port's own interrupt, a queue per CPU, and an IOMMU](../docs/journal/317-devices-irq-dma.md)

---

## 8. virtio: legacy and modern, virtqueues, and mmio

### The idea

**virtio** is a standard interface for *virtual* devices: disks, network cards, consoles, input devices, GPUs, offered by QEMU, KVM and cloud hypervisors. It was designed to be simple to drive, and it teaches every concept a real disk driver needs: discovery, shared rings, DMA and interrupts.

The heart of virtio is the **virtqueue**, three structures in DMA memory:

- a **descriptor table**: each entry (16 bytes) names a piece of memory: physical address, length, flags (`NEXT`: chained to another descriptor; `WRITE`: the device writes this buffer) and the index of the next descriptor;
- the **available ring**: the driver puts the first descriptor index of each request here ("work for you"), then moves its index;
- the **used ring**: the device puts finished requests here (descriptor index and bytes written), then moves its index.

```
 DMA memory of one queue (legacy layout, size N)

 0x0000  descriptor table: N x 16 bytes
         +----------+--------+-------+------+
         | address  | length | flags | next |   one descriptor
         +----------+--------+-------+------+
 16*N    available ring: flags | idx | ring[N] of u16 | used_event
 (next 4 KiB page)
         used ring:      flags | idx | ring[N] of (id u32, len u32) | avail_event

 driver: fill descriptors ─► put head index in available ring ─► move avail idx ─► notify
 device: do the work (DMA) ─► put (id, len) in used ring ─► move used idx ─► interrupt
```

A disk request is a chain of three descriptors: a 16-byte header (read or write, which sector), the data buffer, and one status byte the device writes. The device's registers are only for setup and for the **notify** ("there is something new in queue n"). "The data never goes through them" (entry 014).

There are two generations of the interface:

- **legacy** (virtio 0.9.5): fixed register offsets in an I/O-port BAR, rings in the guest CPU's own byte order;
- **modern** (virtio 1.x): registers in memory BARs found through **vendor-specific PCI capabilities** (ID 0x09: "common configuration", "notify area", "interrupt status", "device configuration"), 64-bit feature negotiation with the `VERSION_1` bit required, and rings always little-endian.

QEMU's devices are **transitional** by default (both), but a device can be modern-only (`disable-legacy=on`), and virtio-gpu has no legacy interface at all.

On machines without PCI, **virtio-mmio** puts the same registers at a fixed memory address: 512 bytes per device, with a magic number "virt" at offset 0, a version (1 legacy, 2 modern) and a device ID (0 means empty).

Before using a device, a driver goes through a **status handshake**: reset (write 0), ACKNOWLEDGE, DRIVER, read the device's features and write the ones it accepts, FEATURES_OK (modern), set up the queues, DRIVER_OK.

### An analogy

A restaurant with a ticket rail. The waiter (driver) writes orders on numbered tickets (descriptors), clips the ticket numbers on the "to cook" rail (available ring), and rings a bell (notify). The kitchen (device) cooks, puts the ticket numbers on the "ready" rail (used ring), and rings back (interrupt). The bell carries no food; the tickets say where everything is.

Where it stops being accurate: in a restaurant the kitchen and the waiter see the same tickets. In a computer they may see *different* copies (CPU caches, compiler reordering), which is why the order of writes and the fences matter.

### How TheTaaJ does it

**The queue** is in the `virtio` crate, pure logic over a pointer to the queue's memory. Free descriptors form a linked list through their own `next` fields, so the queue needs no memory beyond the ring itself. The layout of a legacy queue:

`virtio/src/lib.rs:662-674`
```rust
impl Layout {
    /// Descriptors, then the available ring, then - on the next page -
    /// the used ring. Legacy devices compute the same from the size, so
    /// only the start is ever told to them.
    pub const fn legacy(size: u16) -> Layout {
        let n = size as usize;
        let available = DESC_SIZE * n;
        let available_end = available + 2 + 2 + 2 * n + 2; // flags, idx, ring, used_event
        let used = available_end.next_multiple_of(PAGE);
        let used_end = used + 2 + 2 + 8 * n + 2; // flags, idx, ring of (id, len), avail_event
        Layout { size, available, used, total: used_end.next_multiple_of(PAGE) }
    }
}
```

A `const fn` can be evaluated at compile time when its arguments are constants.

Taking a finished request back: read the used index, and only *after* seeing it changed, read the entry (a fence between), then return the chain's descriptors to the free list. Both things the device writes there are checked (virtio-used-1), and with the event index (doorbell-1) the driver, finding nothing, asks to be interrupted at the next entry and then looks once more, so that an entry the device wrote meanwhile is not left without an interrupt:

`virtio/src/lib.rs:1064-1111`
```rust
    /// A request the device has finished: (its id, bytes it wrote). Its
    /// descriptors are free again.
    ///
    /// Only two things here come from the device, and both are checked
    /// (virtio-used-1): the id - the head of a chain that is with the
    /// device, or the entry is skipped - and the length - at most what
    /// the chain lets it write, or cut to that. Freeing walks the
    /// driver's own record of the chain, never the descriptor table. A
    /// used index more than a ring ahead of what was taken breaks the
    /// queue: None from then on.
    pub fn take_used(&mut self) -> Option<(u16, u32)> {
        loop {
            if self.broken {
                return None;
            }
            // What the device wrote, read from memory rather than from a
            // line the CPU still held (K164).
            self.sync_rings(self.layout.used, 4 + 8 * self.layout.size as usize, false);
            let index = self.read16(self.layout.used + 2);
            if index == self.last_used {
                if !self.event_idx || self.quiet {
                    return None;
                }
                // Interrupt me at the next entry (EVENT_IDX, doorbell-
                // 1) - then look once more: an entry the device wrote
                // before it could see this word was judged by the old
                // one, and may have raised no interrupt. Seen here, it
                // is taken now; otherwise the device sees the new word
                // before its next entry (the fence), and interrupts.
                let at = self.used_event_at();
                self.write16(at, self.last_used);
                fence(Ordering::SeqCst);
                self.sync_rings(at, 2, true);
                self.sync_rings(self.layout.used + 2, 2, false);
                if self.read16(self.layout.used + 2) == self.last_used {
                    return None;
                }
                continue;
            }
            if index.wrapping_sub(self.last_used) > self.layout.size {
                self.broken = true;
                self.lies = self.lies.saturating_add(1);
                return None;
            }
            fence(Ordering::SeqCst); // read the entry only after seeing the index
            let entry = self.layout.used + 4 + 8 * (self.last_used % self.layout.size) as usize;
            let (id, length) = (self.read32(entry), self.read32(entry + 4));
            self.last_used = self.last_used.wrapping_add(1);
```

The ring indexes are 16-bit and wrap: `wrapping_add` makes 65535 + 1 = 0 on purpose. A host test sends 70,000 requests so that they wrap.

**One driver, three transports.** `blk` (and `nic`, the same way) is one program for a legacy PCI device, a modern PCI device and a virtio-mmio place. Only setup, notify and the interrupt acknowledgement differ:

`user/src/bin/blk.rs:75-88`
```rust
/// How the device's registers are reached.
#[derive(Clone, Copy)]
enum Transport {
    /// I/O ports, from this one on: a legacy virtio device on a PCI bus.
    /// (On AArch64 ports are memory, mapped by `ioports_enable`, K207.)
    Ports(u16),
    /// Memory: where the registers are mapped here. Each is 32 bits, at
    /// a multiple of four (`virtio::mmio`) - a legacy place's or a
    /// modern one's: they notify and take interrupts the same way.
    Memory(*mut u32),
    /// A modern device on a PCI bus (K81): its queue's notify register,
    /// in the mapped BAR. Its interrupts are MSI-X messages, or none.
    Notify(*mut u16),
}
```

A Rust `enum` can carry data in each variant: `Ports(u16)` holds a port number, `Memory(*mut u32)` a raw pointer. A `match` on it must handle every variant, so adding a fourth transport is a compile error everywhere it is not handled yet. (Earlier, a variant had `#[cfg(target_arch = "x86_64")]` on it, removing it on AArch64; since entry 346 AArch64 reaches I/O ports through memory, so `Ports` exists on both.)

**The modern interface** (entry 180, K81) is set up by one function for both PCI and mmio, `virtio::modern::start`, written against a `Transport` trait. First the structures are found in the capability list; like the kernel's list walk, it stops after 48 entries so a list "in a circle" ends:

`virtio/src/modern.rs:182-222`
```rust
pub fn structures(read: impl Fn(u8) -> u8) -> Result<Structures, Missing> {
    // The status register's "capabilities list" bit, then the pointer
    // at 0x34 (its low two bits are reserved).
    if read(0x06) & 0x10 == 0 {
        return Err(Missing::NoCapabilities);
    }
    let word = |at: u8| u32::from_le_bytes([read(at), read(at.wrapping_add(1)), read(at.wrapping_add(2)), read(at.wrapping_add(3))]);
    let (mut common, mut notify, mut isr, mut device) = (None, None, None, None);
    let mut multiplier = 0;
    let mut at = read(0x34) & !3;
    for _ in 0..48 {
        if at < 0x40 {
            break;
        }
        if read(at) == CAPABILITY_VENDOR && read(at.wrapping_add(2)) >= 16 {
            let region = Region { bar: read(at.wrapping_add(4)), offset: word(at.wrapping_add(8)), length: word(at.wrapping_add(12)) };
            // BARs 0 to 5 only: the others are reserved (and one kind,
            // PCI_CFG, names none).
            if region.bar <= 5 {
                match read(at.wrapping_add(3)) {
                    COMMON if common.is_none() => common = Some(region),
                    NOTIFY if notify.is_none() && read(at.wrapping_add(2)) >= 20 => {
                        notify = Some(region);
                        multiplier = word(at.wrapping_add(16));
                    }
                    ISR if isr.is_none() => isr = Some(region),
                    DEVICE if device.is_none() => device = Some(region),
                    _ => {}
                }
            }
        }
        at = read(at.wrapping_add(1)) & !3;
    }
    // ...
```

In `blk`, the `read` closure is `taaj::device::config_read` on the device handle: configuration-space reads are the one thing a driver may do directly.

Then the handshake, with the features read back to check the device accepted them:

`virtio/src/modern.rs:474-522`
```rust
pub fn start(transport: &mut impl Transport, wanted: u64, queues: &[Wanted], given: &mut [Given]) -> Result<u64, &'static str> {
    transport.set_status(0); // reset: forget any old queue
    // The device may take a moment: it says 0 when done.
    let mut tries = 0;
    while transport.status() != 0 {
        tries += 1;
        if tries == 1000 {
            return Err("the device does not reset");
        }
        core::hint::spin_loop();
    }
    transport.set_status(legacy::ACKNOWLEDGE);
    transport.set_status(legacy::ACKNOWLEDGE | legacy::DRIVER);
    let offered = u64::from(transport.offered(0)) | u64::from(transport.offered(1)) << 32;
    // ...
    if offered & FEATURE_VERSION_1 == 0 {
        return fail(&mut |s| transport.set_status(s), "the device does not offer the modern interface");
    }
    let accepted = offered & (wanted | FEATURE_VERSION_1);
    transport.accept(0, accepted as u32);
    transport.accept(1, (accepted >> 32) as u32);
    let hello = legacy::ACKNOWLEDGE | legacy::DRIVER;
    transport.set_status(hello | FEATURES_OK);
    if transport.status() & FEATURES_OK == 0 {
        return fail(&mut |s| transport.set_status(s), "the device did not take the features");
    }
    // ...
    transport.set_status(hello | FEATURES_OK | legacy::DRIVER_OK);
    Ok(accepted)
}
```

Because the DMA memory outlives a driver, it is zeroed before the device is given it: "a device that was told DRIVER_OK must not see a ring left by the driver before" (entry 180).

**virtio-mmio on AArch64** (entry 059). The driver chooses the queue size here (legacy PCI devices fix it), taking the largest power of two that fits the 32 KiB it sets aside (`virtio::mmio::queue_size`, `virtio/src/lib.rs:115-133`). QEMU offers 1024, and a queue of 1024 is exactly 32 KiB.

`blk` checks the magic number and device kind itself, although the kernel already did: "it trusts what it reads, not what it was told" (entry 059).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The first disk | virtio, before AHCI or NVMe (entry 014) | AHCI first: virtio is "far simpler ... and teaches every concept a real disk driver needs" |
| One driver or two for PCI and mmio | One `blk` with a `Transport` (entry 059) | A second program `blk-mmio`: "the queue and service code twice" |
| Queue size on mmio | The largest that fits the driver's memory | A fixed 128: "works, and wastes what the device offers" (entry 059) |
| Modern interface | One `start` for both transports, in the crate, host-tested (entry 180) | Writing it into each driver: three copies |
| Modern devices with structures in several BARs | Refused, with a line saying so | Supported: QEMU puts them in one; untestable here |
| A modern device's pin interrupts | Not used: MSI-X, or polling | — |

### See it work

- `make virtio-modern64-test` (entry 180): a PC with `disable-legacy=on` disk and card, and AArch64 with version-2 places. `build/modern64.log` must have `[blk] virtio disk at ..., the modern interface: ...` and `[nic] virtio network card at ..., the modern interface: ...`. One line from that run: `[blk] virtio disk at 00:03.0, the modern interface: 8192 sectors (4096 KiB), a write cache (flushed on commit), queue of 256, MSI-X interrupts`.
- `make aarch64-test` runs `blk` on virtio-mmio twice on one device with `blkcheck`, which makes 390 checks with a writable disk (entry 287) and then compares the disk image file read from outside.
- On the host: `cd virtio && cargo test` (26 tests, against a simulated disk that plays the device's part).

### Read more

- [014 The Disk](../docs/journal/014-the-disk.md)
- [058 Devices without a bus](../docs/journal/058-devices-without-a-bus.md)
- [059 One driver, two machines](../docs/journal/059-one-driver-two-machines.md)
- [180 virtio's modern interface](../docs/journal/180-virtio-modern.md)

---

## 9. The block drivers: virtio-blk, AHCI with NCQ, NVMe

### The idea

A **block device** is storage addressed in fixed-size **blocks** or **sectors** (traditionally 512 bytes; many modern disks use 4096). Three kinds of disk controller matter on PCs and virtual machines:

- **virtio-blk** (section 8): virtual machines only.
- **AHCI** (Advanced Host Controller Interface): Intel's standard for SATA controllers, in every PC since about 2005. The **HBA** (host bus adapter) has registers in BAR 5 (the "ABAR"): a few for the whole controller, then 0x80 bytes for each of up to 32 **ports** (a port is one cable, one disk). Commands are ATA commands carried as **FISes** (frame information structures). Each port reads its commands by DMA from a **command list** of 32 slots; each slot's header points at a **command table** holding the FIS and a **PRD table** (physical region descriptors: "the data is at physical X, N bytes"). The driver sets a slot's bit in the port's **PxCI** (command issue) register; the HBA clears it when the command is done.
- **NVMe** (NVM Express): designed for flash over PCI Express. Instead of per-port registers it uses **queue pairs** in memory: a **submission queue** (SQ) of 64-byte commands the driver writes, and a **completion queue** (CQ) of 16-byte answers the controller writes. The driver writes the new SQ tail to a **doorbell** register; the controller interrupts when it has written answers. Queue pair 0 is the **admin** queue (identify, create queues); reads and writes go through I/O queues. Data is described by **PRPs** (physical region pages). A controller can divide its flash into **namespaces**, each with its own size and block size.

**Several requests in flight.** A single request at a time wastes a modern disk. A SATA disk with **NCQ** (native command queueing) takes up to 32 commands at once and chooses the order (a spinning disk reads what is under its heads first). An NVMe SSD works on many commands in parallel, across many queues. To use this, the driver must give each in-flight request its own buffer and track which answer belongs to which request.

How does a driver know an NVMe answer is new, without the controller clearing the ring? Each answer carries a **phase bit**. The controller writes 1s on its first pass round the ring, 0s on the second, and so on. The driver expects phase 1 until its head wraps, then 0.

```
 NVMe queue pair (one I/O queue, 16 entries)

  SQ (driver writes)                     CQ (controller writes)
  +---+---+---+---+---...               +---+---+---+---...
  |cmd|cmd|   |   |                     |ans|ans|   |      each answer: command id,
  +---+---+---+---+---...               +---+---+---+---...  status, phase bit
        ^tail ─► SQ tail doorbell               ^head ─► CQ head doorbell
  driver: write command at tail,        driver: entry at head new? (phase == expected)
          tail += 1, ring doorbell              read it, head += 1, flip expected
                                                phase on wrap, ring CQ doorbell
```

### An analogy

AHCI is a post office with 32 numbered counters per cable: you fill a form at counter 3, press its bell, and wait for the light over counter 3 to go out. NVMe is a conveyor belt of orders and a second belt of answers; the colour of the answer cards changes every lap, so you can tell this lap's cards from last lap's without anyone clearing the belt.

Where it stops being accurate: post office counters do not reorder your forms. With NCQ the disk chooses the order, so two requests for the same sector in flight together can complete either way round. TheTaaJ's protocol therefore says clients must wait for the first before sending an overlapping one.

### How TheTaaJ does it

**One protocol, many drivers.** Every disk driver (`blk`, `ahci`, `nvme`, and `usbstorage` for sticks) serves the same protocol, `abi::block`, on two channels: one that may write (the file service's) and one that may only read (the shell's). The request loop is shared code, `taaj::block_service`; a driver only implements how sectors move:

`user/src/block_service.rs:32-62`
```rust
/// A disk, as a driver drives it.
pub trait Device {
    /// How many sectors it has, and whether it refuses writes.
    fn sectors(&self) -> u64;
    fn read_only(&self) -> bool;
    /// `count` sectors (1 to block::SECTORS_MAX, inside the disk -
    /// checked before this is called) from `sector` on, between the disk
    /// and the data buffer. Returns a block status.
    fn transfer(&mut self, write: bool, sector: u64, count: u32) -> u8;
    /// The first `length` bytes of the data buffer, which holds at
    /// least block::SECTORS_MAX sectors.
    fn data(&mut self, length: usize) -> &mut [u8];
    /// Everything written so far, out of the disk's cache and onto the
    /// medium (block::FLUSH). Returns a block status. No default: each
    /// driver must say how its disk does it - or why it need not.
    fn flush(&mut self) -> u8;
    /// block::SHUT_DOWN: the power is about to go (K8). A flush, unless
    /// the disk has more to be told. Returns a block status.
    fn shut_down(&mut self) -> u8 {
        self.flush()
    }
    /// Whether there is a disk at all: a driver for removable ones may
    /// have none. Every request is then answered NO_MEDIUM.
    fn present(&self) -> bool {
        true
    }
    /// How many requests it takes at once (K10), said in INFO's answer:
    /// one, for a driver served by `serve`.
    fn depth(&self) -> usize {
        1
    }
```

`&mut [u8]` is a **slice**: a borrowed view of a run of bytes, with its length. The methods with bodies (`shut_down`, `present`, `depth`) are defaults; `flush` has none on purpose, so every driver must decide.

**Several requests at once (K10, entry 287).** The user chose a queue depth of 8. The messages did not change: each request already carried its own reply channel, so answers can be told apart. Only the rules changed: a driver may answer in any order; overlapping requests in flight together are not ordered; FLUSH and SHUT_DOWN wait for every write before them; INFO's answer gained a tenth byte, the depth. A second trait, `Queued`, serves drivers that can do this:

`user/src/block_service.rs:350-388`
```rust
/// The most requests one driver has in flight: 8 (the user's choice,
/// journal entry on K10) - 1 MiB of data buffers, enough to keep an
/// NVMe disk busy. More gains little until fs sends more (J78).
pub const DEPTH_MAX: usize = 8;

/// A disk that can have several transfers in flight.
pub trait Queued {
    fn sectors(&self) -> u64;
    fn read_only(&self) -> bool;
    /// How many transfers it can have in flight: slots 0 to depth - 1.
    /// At least 1, at most DEPTH_MAX.
    fn depth(&self) -> usize;
    /// The first `length` bytes of `slot`'s data buffer, which holds at
    /// least block::SECTORS_MAX sectors. Not while the slot's transfer
    /// is in flight: the device owns it then.
    fn slot_data(&mut self, slot: usize, length: usize) -> &mut [u8];
    /// Starts moving `count` sectors from `sector` on (checked) between
    /// the disk and `slot`'s buffer. block::OK if it started - it then
    /// finishes later, through `finished` - else the status to answer.
    fn start(&mut self, slot: usize, write: bool, sector: u64, count: u32) -> u8;
    /// A transfer that has finished: its slot, and its block status.
    fn finished(&mut self) -> Option<(usize, u8)>;
    /// What to wait on for `finished` to have news: its interrupt. None:
    /// the driver is polled.
    fn interrupt(&self) -> Option<Handle>;
    /// Its other interrupts, if it has several (K79: a queue each, on
    /// CPUs of their own): any of them is news too.
    fn more_interrupts(&self) -> &[Handle] {
        &[]
    }
    /// After its interrupt came, before `finished` is asked.
    fn interrupt_seen(&mut self) {}
    /// As `Device::flush` and `shut_down`. Called only with nothing in
    /// flight.
    fn flush(&mut self) -> u8;
    fn shut_down(&mut self) -> u8 {
        self.flush()
    }
}
```

Each slot has its own 128 KiB data buffer in the DMA memory (the device needs physical addresses, so it cannot use the client's memory). That is why `blk` has 265 pages of DMA (9 for the queue and headers, then 8 x 32) and `ahci` 257. INFO, STALL and the crash tests are answered at once, not queued behind the disk, because `init`'s watchdog asks INFO every second.

**AHCI** (entry 084). The kernel knows only that the class is `01.06.01`; everything about ports, FISes and sectors is in the `ahci` crate. Taking a disk over from the firmware has one step that turned out to matter more than it looks: *stop the port, and wait until it confirms, before giving it new lists*. SeaBIOS leaves the port running with its own command list in memory the kernel now owns; without the stop, QEMU went on reading the firmware's list and IDENTIFY never came back.

NCQ came in entry 288 (K9). A queued command is READ or WRITE FPDMA QUEUED, with the slot number as its **tag**:

`ahci/src/lib.rs:394-416`
```rust
/// The command FIS of a queued read or write (NCQ): the count in the
/// features register (0 means 65536), the slot's tag in the count
/// register's bits 7:3, the device register's LBA bit set (the standard
/// requires it; its FUA bit, 7, stays clear: the cache is emptied by
/// FLUSH CACHE, as without NCQ).
pub fn queued_fis(write: bool, lba: u64, count: u32, tag: u8) -> [u8; 20] {
    let mut fis = [0u8; 20];
    fis[0] = ata::FIS_H2D;
    fis[1] = ata::FIS_COMMAND;
    fis[2] = if write { ata::WRITE_FPDMA_QUEUED } else { ata::READ_FPDMA_QUEUED };
    fis[3] = count as u8;
    let l = lba.to_le_bytes();
    fis[4] = l[0];
    fis[5] = l[1];
    fis[6] = l[2];
    fis[7] = ata::DEVICE_LBA;
    fis[8] = l[3];
    fis[9] = l[4];
    fis[10] = l[5];
    fis[11] = (count >> 8) as u8;
    fis[12] = tag << 3;
    fis
}
```

Issuing: everything in memory first, a fence, then the slot's bit in **PxSACT** (for a queued command) and in **PxCI**:

`ahci/src/lib.rs:864-892`
```rust
    /// Puts a command in slot `n` and issues it: the FIS, a PRD entry
    /// for slot n's buffer if data moves, the header; then PxSACT's bit
    /// for a queued command, and PxCI's.
    fn send(&mut self, n: usize, fis: &[u8; 20], bytes: u32, write: bool) {
        let at = |offset| port::register(self.port, offset);
        let table = self.dma.physical(layout::table(n));
        self.dma.zero(layout::table(n), 0x80);
        self.dma.write_bytes(layout::table(n), fis);
        // A command that moves no data (FLUSH CACHE) has no PRD entry.
        let prds = u16::from(bytes > 0);
        if bytes > 0 {
            self.dma.write_words(layout::prdt(n), &prd(self.dma.physical(layout::data(n)), bytes));
        }
        self.dma.write_words(layout::COMMAND_LIST + 32 * n, &command_header(write, prds, table));
        // Everything above is in memory before the HBA is told: on a CPU
        // that may reorder stores to memory and to devices, a barrier.
        fence(Ordering::SeqCst);
        if self.in_flight == 0 {
            // Nothing old is mistaken for this - but not with commands in
            // flight, whose news it would lose.
            self.hba.write(at(port::IS), u32::MAX);
        }
        if fis[2] == ata::READ_FPDMA_QUEUED || fis[2] == ata::WRITE_FPDMA_QUEUED {
            self.hba.write(at(port::SACT), 1 << n);
        }
        self.hba.write(at(port::CI), 1 << n);
        self.in_flight |= 1 << n;
        self.deadline[n] = self.hba.ticks() + COMMAND_WAIT;
    }
```

A command is finished when both its PxSACT and PxCI bits are clear. `poll` reports one finished slot at a time, in whatever order they finish:

`ahci/src/lib.rs:805-829`
```rust
    /// A command that has ended: its slot, and how. None while every
    /// command in flight is still going (or none is). A failure of one
    /// queued command fails every other the disk had not finished
    /// (`Failure::Aborted`): the port is stopped and started again.
    pub fn poll(&mut self) -> Option<(usize, Result<(), Failure>)> {
        if self.failing == 0 && self.in_flight != 0 {
            self.look();
        }
        let ended = |bits: u32| (bits != 0).then(|| bits.trailing_zeros() as usize);
        if let Some(n) = ended(self.failing) {
            self.failing &= !(1 << n);
            let failure = self.failure;
            // The others were aborted by this one's failure.
            if let Failure::Disk { .. } = failure {
                self.failure = Failure::Aborted;
            }
            return Some((n, Err(failure)));
        }
        let at = |offset| port::register(self.port, offset);
        let busy = self.hba.read(at(port::SACT)) | self.hba.read(at(port::CI));
        let n = ended(self.in_flight & !busy)?;
        self.in_flight &= !(1 << n);
        fence(Ordering::SeqCst); // the data is read after this, not before
        Some((n, Ok(())))
    }
```

`trailing_zeros` counts the zero bits at the low end of a number, so it finds the lowest set bit: the lowest slot that ended. The depth is the least of four things: the slots the DMA memory holds, the HBA's command slots, the disk's queue depth (IDENTIFY word 75), and 8. NCQ is used only when the HBA (CAP bit 30) and the disk (word 76 bit 8) both have it and the disk speaks 48-bit LBA. Otherwise the same `begin`/`poll` go one command at a time.

The `look` helper clears the port's interrupt status *before* looking at PxCI and PxSACT, for the same reason as virtio's "seen first" (section 4).

**NVMe** (entry 085). The kernel hands BAR 0 cut short at the MSI-X table (section 3). The crate makes the queues, reads IDENTIFY, splits each request into commands no bigger than the controller's limit (**MDTS**, the maximum data transfer size), and points each command into one PRP list that is written once at start. Several commands in flight (K10, entry 287) and several queues (K79, entry 317) followed. `poll` looks at each completion queue in turn, starting after the last one that answered:

`nvme/src/lib.rs:1202-1243`
```rust
    /// A slot whose command has finished, and how (K10); None if none
    /// has yet. A command past COMMAND_WAIT, or a controller that says it
    /// failed: the controller is reset, and every slot in flight fails.
    pub fn poll(&mut self) -> Option<(usize, Result<(), Failure>)> {
        if let Some(kept) = self.stash.iter_mut().find_map(Option::take) {
            return Some(kept);
        }
        if self.flight.iter().all(Option::is_none) {
            return None;
        }
        // Each queue's CQ, round from where the last look stopped (K79).
        for k in 0..self.queues {
            let q = (self.next_poll + k) % self.queues;
            let mut pair = self.io[q];
            let answer = Completion::from_words(self.dma.read_words::<4>(pair.cq + 16 * pair.head as usize));
            if answer.phase == pair.phase {
                // As in `run`: the rest only after the phase said it is new.
                fence(Ordering::SeqCst);
                pair.head = (pair.head + 1) % pair.entries;
                if pair.head == 0 {
                    pair.phase = !pair.phase;
                }
                self.io[q] = pair;
                self.next_poll = q + 1;
                self.bus.write(reg::cq_head(pair.id, self.stride), pair.head);
                self.keep(answer.id, answer.status);
                return self.stash.iter_mut().find_map(Option::take);
            }
        }
        let now = self.bus.ticks();
        let late = self.flight.iter().flatten().any(|&(_, sent)| now >= sent + COMMAND_WAIT);
        let failure = if self.bus.read(reg::CSTS) & reg::CSTS_FATAL != 0 {
            Failure::Fatal
        } else if late {
            Failure::TimedOut
        } else {
            return None;
        };
        // Every slot in flight fails; `reset` stashes them.
        let _ = self.reset_failing(failure);
        self.stash.iter_mut().find_map(Option::take)
    }
```

`read_words::<4>` uses a **const generic**: the function returns `[u32; N]` for the `N` the caller names, so the 16-byte answer layout is spelled once, as a type, and its size is checked by the compiler.

**4 KiB blocks** (entry 262, K8). Many SSDs are formatted with 4096-byte blocks, but everything above the driver counts 512-byte sectors. The NVMe driver now serves such a namespace in sectors: a read reads the whole blocks and moves the sectors asked for to the buffer's start; a write that starts or ends inside a block first reads that block into a `scratch` page and fills in the bytes it was not asked to write (a *read-modify-write*):

`nvme/src/lib.rs:1312-1354`
```rust
    pub fn transfer_in(&mut self, slot: usize, write: bool, sector: u64, count: u32) -> Result<(), Failure> {
        assert!(count >= 1 && count <= self.sectors_max(), "a transfer of {count} sectors");
        assert!(slot < self.depth, "slot {slot} of {}", self.depth);
        let data_at = self.slot_at(slot);
        self.awake()?;
        let per = u64::from(self.per_block);
        let (first, last) = (sector / per, (sector + u64::from(count) - 1) / per);
        let blocks = (last - first + 1) as u32;
        let block = self.namespace.block_size as usize;
        let head = (sector % per) as usize * SECTOR;
        let length = count as usize * SECTOR;
        let tail = head + length; // where the data ends in the blocks
        let whole = blocks as usize * block;
        if write && (head != 0 || tail != whole) {
            // SAFETY: the slot's data is inside the memory (`start`'s
            // layout, `new`'s promise).
            let data = unsafe { self.dma.base.add(data_at) };
            // SAFETY: `head + length` is at most `data_max` (`sectors_max`
            // leaves a block's room at each end); `copy` allows overlap.
            unsafe { core::ptr::copy(data, data.add(head), length) };
            let scratch = self.scratch;
            if head != 0 {
                self.blocks(false, first, 1, scratch)?;
                // SAFETY: `scratch` holds a block, and `head` is less.
                unsafe { core::ptr::copy_nonoverlapping(self.dma.base.add(scratch), data, head) };
            }
            // ...
        }
        self.blocks(write, first, blocks, data_at)?;
        if !write && head != 0 {
            // SAFETY: as above.
            let data = unsafe { self.dma.base.add(data_at) };
            // SAFETY: `head + length` is inside the data, as above.
            unsafe { core::ptr::copy(data.add(head), data, length) };
        }
        Ok(())
    }
```

`core::ptr::copy` is like C's `memmove` (the ranges may overlap); `copy_nonoverlapping` like `memcpy`. Both are `unsafe` because the compiler cannot check the pointers.

The DMA layouts, side by side:

```
 blk (virtio)              ahci                           nvme (one queue shown)
 0x0000 virtqueue          0x0000 command list (32 hdrs)  0x0000 admin SQ
 0x8000 slot headers       0x0400 received FIS            0x1000 admin CQ
        + status bytes     0x0800 8 command tables        0x2000 I/O SQ
 0x9000 slot 0 data 128K   0x1000 slot 0 data 128K        0x3000 I/O CQ
        slot 1 data ...           slot 1 data ...         0x4000 PRP list
        (8 slots)                 (8 slots)               0x5000 data slots,
                                                                 then scratch
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where AHCI/NVMe knowledge lives | A crate per controller; the kernel matches the PCI class only (entries 084, 085) | Recognising ports or namespaces in the kernel: "the kernel stays mechanism" |
| One request loop | `taaj::block_service`, shared by every disk driver | A loop in each driver: "the loop was the only part worth sharing" (entry 084) |
| Taking an AHCI controller over | Stop the one port, give it new lists | A whole-controller reset: "a real disk can take seconds to come back" (entry 084) |
| Taking an NVMe controller over | Always off, then on: forgets every old queue | Reusing what is there: "the old queues are in memory I can't trust" (entry 085) |
| NVMe transfer size | Split each request at MDTS, sharing one PRP list | Refusing controllers with a small MDTS: "real ones go as low as 32 or 64 KiB" (entry 085) |
| Several requests in flight | Depth 8, the request's own reply channel tells answers apart, `blk` and `nvme` first, then AHCI's NCQ (entries 287, 288) | Changing the messages: the reply channel already identified each request |
| An NCQ error | Every unfinished command fails; the port is restarted | READ LOG EXT to fail only the guilty one: "still missing" (entry 288) |
| 4 KiB NVMe blocks | Served as 512-byte sectors with read-modify-write (entry 262) | Refusing them (the first driver did); changing the block protocol to 4 KiB: fs and the partition code count in sectors |
| Blocks bigger than 4 KiB | Refused: `scratch` is one page | — |

Measured gains under QEMU (journal figures, one machine): `blk` 8 reads together 8.8 ms against 10.7 ms one at a time, about 18% (entry 287); AHCI with NCQ 3.6 against 4.3 ms, about 16% (entry 288). The gain is meant for real disks; the file service still sends one request at a time, so only `disk check` uses it today.

### See it work

On TheTaaJ, with `make run64 RUN_DISK_BUS=sata RUN_DISK=build/sata-disk.img` (or `RUN_DISK_BUS=nvme ... build/nvme-disk.img`), type:

| Type | You should see |
|---|---|
| `disk` | `disk: 32768 sectors of 512 bytes (16384 KiB)` |
| `disk check` | `disk check: all 10 checks passed` (10 since entry 288 added the 8-reads-in-flight check), and a line `disk check: 8 reads in flight: A us together, B us one at a time` |
| `disk read 0` | `0000  4a 41 46 53 ...  JAFS...`, the file system's signature |

The automated tests, from the test scripts:

- `make ahci64-test` (about 41 s alone, entry 084): two machines; `ahci-test.sh` requires `[ahci] AHCI 1.0 controller at 00:1f.2, 6 ports; disk on port 3: QEMU HARDDISK, 24576 sectors (12 MiB), 8 at once (NCQ), MSI interrupts` on the q35, and `disk check: all 10 checks passed`.
- `make nvme64-test`: `nvme-test.sh` requires, on the q35, `... blocks of 4096 bytes, 16 KiB a command, 8 at once in 4 queue(s)`, and on the PC `blocks of 512 bytes, 128 KiB a command, ...`.
- On the host: `cd ahci && cargo test` (NCQ: 8 queued reads finished last first, each landing in its own slot; an error with 4 in flight), `cd nvme && cargo test` (`a_namespace_of_4k_blocks_is_served_in_sectors`: 200 reads and writes at random sectors compared with a copy).

### Read more

- [014 The Disk](../docs/journal/014-the-disk.md)
- [084 SATA disks: an AHCI driver](../docs/journal/084-sata-disks.md)
- [085 NVMe disks](../docs/journal/085-nvme-disks.md)
- [262 Disks told before the power goes, and NVMe disks of 4 KiB blocks](../docs/journal/262-devices-storage.md)
- [287 Several disk requests at once](../docs/journal/287-disk-queue.md)
- [288 NCQ: a SATA disk with 8 commands in flight](../docs/journal/288-ahci-ncq.md)
- [317 ... a queue per CPU ...](../docs/journal/317-devices-irq-dma.md)

---

## 10. Network cards: virtio-net and the Intel e1000

### The idea

A network card moves **Ethernet frames**: 6 bytes of destination address (a **MAC address**), 6 of source, 2 of type (`0x0800` IPv4, `0x0806` ARP), then 46 to 1500 bytes of payload. Entry 062 put the difference from a disk in one line: "A disk only answers. A card also speaks first." Frames arrive whenever someone sends them, so the card must always have empty buffers ready *before* a frame comes.

Both virtio-net and Intel's cards use **descriptor rings**: arrays of descriptors in DMA memory, each naming one buffer. Intel's e1000 family uses two index registers per ring: **head** (the card's position) and **tail** (the driver's). The card owns the descriptors from head up to tail. One descriptor is always left empty, so that "head equals tail" can only mean "empty".

```
 e1000 receive ring (32)                    transmit ring (16)
 ┌──┬──┬──┬──┬──┬──┬──┬──┐                  ┌──┬──┬──┬──┬──┬──┐
 │DD│DD│  │  │  │  │  │  │                  │DD│  │  │  │  │  │
 └──┴──┴──┴──┴──┴──┴──┴──┘                  └──┴──┴──┴──┴──┴──┘
  ↑rx_next  ↑RDH (card fills here)      ↑     ↑tx_clean   ↑TDH ↑TDT=tx_tail
                         RDT (last given)┘     (oldest)   (card sends from here)
```

(Diagram from entry 087.) When the card fills a receive buffer it writes the length and sets **DD** ("descriptor done") in the descriptor's status.

### An analogy

A post room with a row of empty pigeonholes. The postman (card) fills the next empty hole and puts a flag on it; the clerk (driver) takes letters out of flagged holes, removes the flag, and moves the "you may fill up to here" marker on.

Where it stops being accurate: the pigeonholes are shared at the level of cache lines, not holes; on a non-coherent board, writing back one hole could overwrite a neighbour (section 5).

### How TheTaaJ does it

**virtio-net** (`nic`, entry 062) has two virtqueues: receive, kept full of 32 empty buffers, and transmit, with 8 buffers. A frame bigger than one message (1024 bytes) travels between programs as `PART` + `LAST` messages, with `DROP` for a half-sent frame. The details of the frame protocol and the network stack above it are in [14-networking](14-networking.md).

**The Intel e1000** (entry 087) is the card QEMU, VirtualBox and VMware give by default (82540EM), plus the 82574L. The `e1000` crate holds the registers, descriptors and `Card<B: Bus>`; the client side is `taaj::nic_service`, shared by `nic` and `e1000` as `block_service` is shared by the disk drivers. Receiving walks the ring from `rx_next` while DD is set, reads the rest of the descriptor only after the fence, and gives each descriptor back by clearing DD, then writes RDT once for all it took - or, as the driver asks (`give_back_in_batches`), once 16 are untold, as Linux's e1000e does (net-fast-1: each register write is an exit to the hypervisor):

`e1000/src/lib.rs:643-697`
```rust
    pub fn receive(&mut self, mut pass: impl FnMut(Option<&[u8]>, bool)) -> usize {
        let mut taken = 0;
        // The last descriptor given back: the card told once, at the end
        // (net-fast-1; a register write is an exit to the hypervisor, and
        // Linux's e1000 too writes RDT once for many) - with
        // `give_back_in_batches`, only once RX_TELL_AFTER are untold.
        let mut given = None;
        while taken < RX_DESCRIPTORS {
            let at = layout::RX_RING + self.rx_next * desc::SIZE;
            let status = self.dma.read8(at + desc::RX_STATUS);
            if status & desc::DD == 0 {
                break;
            }
            // The rest of the descriptor, and the buffer, are read only
            // after DD was seen.
            fence(Ordering::Acquire);
            let length = usize::from(self.dma.read16(at + desc::LENGTH)).min(BUFFER);
            let errors = self.dma.read8(at + desc::RX_ERRORS);
            let whole = status & desc::EOP != 0;
            // Checked: the card looked at both sums (it did not say to
            // ignore it), and found no error in either. A sum it found
            // wrong is not a reason to drop the frame: it goes on
            // unchecked, and is checked again in software - QEMU's
            // 82574L calls some right ones wrong (K58: losing them took
            // TCP in from 26 MB/s to 4).
            let sums_wrong = errors & (desc::RX_TCPE | desc::RX_IPE) != 0;
            let checked = !sums_wrong && status & desc::RX_IXSM == 0 && status & (desc::RX_TCPCS | desc::RX_IPCS) == desc::RX_TCPCS | desc::RX_IPCS;
            let errors = errors & !(desc::RX_TCPE | desc::RX_IPE);
            if whole && !self.rx_discarding && errors == 0 {
                pass(Some(self.dma.slice(layout::RX_BUFFERS + self.rx_next * BUFFER, length)), checked);
            } else if whole {
                // The last piece of a frame too big for a buffer, or a
                // damaged one: one frame lost.
                pass(None, false);
            }
            // Not the end of a frame: its other pieces follow.
            self.rx_discarding = !whole;

            // Given back: status cleared, then it is the card's again.
            self.dma.write8(at + desc::RX_STATUS, 0);
            given = Some(self.rx_next);
            self.rx_next = (self.rx_next + 1) % RX_DESCRIPTORS;
            taken += 1;
        }
        self.rx_untold += taken;
        if let Some(last) = given {
            if !self.rx_batching || self.rx_untold >= RX_TELL_AFTER {
                self.rx_untold = 0;
                // Every status cleared before the card may take them again.
                fence(Ordering::Release);
                self.bus.write(reg::RDT, last as u32);
            }
        }
        taken
    }
```

`impl FnMut(...)` is a closure the function may call several times and that may change what it captured; the driver passes one that hands each frame to the service. `Acquire` and `Release` fences are the one-directional forms: nothing after an acquire may move before it, nothing before a release may move after it. The loop is bounded by `RX_DESCRIPTORS` on purpose (see the table). The lines that read the card's checksum flags are later work (K58) than entry 087, whose first version left all checksums to the network stack.

Setting up follows the manual's order: reset (CTRL.RST; this makes the card forget everything an earlier driver gave it, which makes a restart safe), mask interrupts, read the MAC address from RAL0/RAH0, link up, the receive ring (RDT = 255 of 256 since net-fast-1; 31 of 32 before), the transmit ring.

Interrupts: the 82540EM has no MSI, only a pin, so its driver **polls** every tick (10 ms). The 82574L has MSI and MSI-X; the driver asks for MSI only, because MSI-X mode needs per-cause routing (the IVAR register) that this driver does not program. (Later, K79 gave the 82574L MSI-X: a vector each for receive, transmit and the rest.) A difference from virtio that changed a test: the e1000 filters frames by destination address itself, so the driver never sees frames for other cards.

**Fewer exits** (net-fast-1). Every register access is an exit to the hypervisor, so the driver makes as few as Linux's e1000e does: TDT is written once a batch of frames (`batch_sends`, `kick`), not once a frame; RDT once 16 receive buffers are given back (`give_back_in_batches`); and an MSI-X vector of the queues alone is answered without reading ICR (`queue_interrupt_seen`), whose causes cleared themselves. The rings grew to 256 descriptors each way, so that a 64 KiB window of frames fits the receive ring and the transmit ring holds 25 of the longest segments to cut up (it held one). On QEMU's 82574L (bench-1's machine) this took TCP in from about 75 MB/s to 470 and out from 40 to 260, both now ahead of Linux's e1000e driver on the same card (about 260 and 230). Asking for a send-done interrupt only while the transmit ring is full, as virtio's queue does, was tried and left out: a reply then took a quarter longer, for no more throughput.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the client half lives | `taaj::nic_service`, shared by `nic` and `e1000` (entry 087) | Copying ~250 lines: "two copies ... would drift apart" |
| How cards are recognised | Vendor 8086 and four device numbers | By class (02.00): "every vendor's card has it, and each speaks its own registers" |
| Interrupt | MSI, else polled; never MSI-X | MSI-X with IVAR: "more code for one model, and nothing to gain with one queue". Pin interrupts: need `_PRT` from AML |
| Bound on `receive` | At most one ring's worth per call | Unbounded: a card that keeps marking descriptors done "would keep the driver there for ever and starve its clients" |
| Slow listener (virtio-net, entry 062) | Drop the frame and count it | Wait for it: "one stuck program would stop the card for all" |
| Card has no room to send | Stop reading requests; the client gets `QueueFull` | Refuse silently: "later a TCP would see it as loss on a wire that lost nothing" (entry 062) |

### See it work

`make run64 RUN_NIC=e1000 RUN_DISK=build/e1000-disk.img` (entry 087's testing note). In the log:

```
[e1000] Intel 82540EM at 00:04.0: address 52:54:00:12:34:56, link up, rings of 32 and 16, polled
```

Then in TheTaaJ's shell, `ping 10.0.2.2 3` gives three lines `56 bytes from 10.0.2.2: seq=N ttl=255 time under 10 ms` and `3 sent to 10.0.2.2, 3 answered`. Automated: `make e1000-64-test` (four cards), `make net64-test`. On the host: `cd e1000 && cargo test` (17 tests against `Sim`, a simulated card).

### Read more

- [062 A network card](../docs/journal/062-a-network-card.md)
- [087 Intel Ethernet: an e1000 driver, beside nic](../docs/journal/087-e1000-intel-ethernet.md)

---

## 11. USB: xHCI, keyboards and mice, sticks, hubs, and USB as a bus

### The idea

**USB** (Universal Serial Bus) is a tree. At the root is a **host controller** in the computer; its **root ports** are the sockets. A **hub** is a device with ports of its own, so devices can sit several **tiers** below the root. Every device is **enumerated** when it appears: the host resets its port, gives it an address, reads its **descriptors** (a device descriptor with vendor, product and class; a configuration descriptor listing its **interfaces** and their **endpoints**), and chooses a configuration. An endpoint is a one-way pipe: **control** (endpoint 0, for setup requests), **interrupt** (small periodic reports, used by keyboards), **bulk** (large transfers, used by storage).

**xHCI** (eXtensible Host Controller Interface) is the one controller design on every PC since about 2012; it replaced UHCI, OHCI and EHCI and handles every speed, from a 1.5 Mbit/s keyboard to a 5 Gbit/s disk. It is driven almost entirely through memory:

- **TRBs** (transfer request blocks), 16 bytes each, in **rings**: a **command ring** (driver to controller: "enable a slot", "address this device"), a **transfer ring** per endpoint, and an **event ring** (controller to driver: "command done", "transfer done", "port changed");
- a **cycle bit** in each TRB decides who owns it. The producer writes TRBs with its current cycle value; the consumer takes TRBs while their bit matches what it expects. At the end of a ring a **Link TRB** points back to the start with a "toggle" flag: both sides flip their cycle there, so last lap's TRBs never look new;
- **contexts** describe each device to the controller: a slot context (port, speed, route) and an endpoint context per endpoint. **Doorbells** say "there is new work on this ring".

**Device classes** define what common kinds of device say:

- **HID** (human interface devices). In the simple **boot protocol** a keyboard sends an 8-byte **report**: byte 0 the eight modifier keys as bits, bytes 2-7 up to six keys held, as HID **usage** codes. It is a picture of what is held *now*, not press and release events. A mouse sends 3 bytes: buttons, x and y movement.
- **Mass storage** with the **Bulk-Only Transport (BOT)**. A USB stick is a **SCSI** disk inside. Each command is three steps on two bulk endpoints: a 31-byte **CBW** (command block wrapper: "USBC", a tag, the length and direction of the data, the SCSI command), the data, and a 13-byte **CSW** (command status wrapper: "USBS", the tag, the residue, a status). When a step fails, the device **stalls** the endpoint, and the host must clear the stall.
- **Hubs**: a hub reports changes on its **status-change endpoint** as a bitmap (bit N for port N); the host then reads the port's status and must clear its **change bits**. A **USB 3 hub** differs: its own descriptor type (0x2A), different port status bits, and it must be told its depth (SET_HUB_DEPTH) before its ports work.

**Hotplug** means devices arrive and leave while the system runs; the driver learns of it from port-change events (root ports) or hub reports.

### An analogy

A USB controller is a sorting office with three conveyor belts: one for instructions to the office, one per customer for parcels, and one for receipts coming back. A flag on each parcel says whose turn it is to touch it, and at the end of the belt everyone agrees to flip what the flag means.

Where it stops being accurate: in a real office a lost receipt is noticed. Entry 088 found that QEMU drops port-change events raised while the controller is stopped, so a device plugged in at boot was never announced. The driver must also look at every port once after starting.

### How TheTaaJ does it

**The rings and the cycle bit**, in the `usb` crate. Writing a TRB: the control word, which holds the cycle bit, is written last, after a fence, so the TRB is not the controller's until it is complete:

`usb/src/xhci.rs:363-385`
```rust
    /// Writes one TRB and returns its address. The control word, which
    /// holds the cycle bit, is written last: until then the TRB is not
    /// the controller's.
    fn push(&mut self, dma: &mut Dma, parameter: u64, status: u32, control: u32) -> u64 {
        let at = self.base + 16 * self.enqueue;
        dma.write64(at, parameter);
        dma.write32(at + 8, status);
        fence(Ordering::SeqCst);
        dma.write32(at + 12, (control & !trb::CYCLE) | u32::from(self.cycle));
        let address = dma.physical(at);
        self.enqueue += 1;
        if self.enqueue == self.size - 1 {
            // The Link TRB, back to the start; the cycle flips there.
            let link = self.base + 16 * self.enqueue;
            dma.write64(link, dma.physical(self.base));
            dma.write32(link + 8, 0);
            fence(Ordering::SeqCst);
            dma.write32(link + 12, trb::LINK << 10 | trb::TOGGLE | u32::from(self.cycle));
            self.enqueue = 0;
            self.cycle = !self.cycle;
        }
        address
    }
```

Reading the event ring is the mirror image: an event is new while its cycle bit equals the driver's expected cycle; after reading, the driver tells the controller how far it has read (ERDP):

`usb/src/xhci.rs:853-870`
```rust
    fn take_event(&mut self) -> Option<Event> {
        let at = layout::EVENT_RING + 16 * self.event_index;
        let control = self.dma.read32(at + 12);
        if (control & trb::CYCLE != 0) != self.event_cycle {
            return None;
        }
        fence(Ordering::Acquire);
        let event = Event::from_trb(self.dma.read64(at), self.dma.read32(at + 8), control);
        self.event_index += 1;
        if self.event_index == RING_PAGE {
            self.event_index = 0;
            self.event_cycle = !self.event_cycle;
        }
        // Read up to here: the controller may write over what is behind.
        let dequeue = self.dma.physical(layout::EVENT_RING + 16 * self.event_index) | int::ERDP_BUSY;
        self.bus.write64(self.runtime + int::ERDP, dequeue);
        Some(event)
    }
```

Starting the controller (entry 088): take it from the firmware through the "USB Legacy Support" capability (set the OS-owned bit, wait for the BIOS to drop its bit), stop and reset it, give it the device-context array, the command ring and one event ring, and run. Then every port is looked at once.

**Descriptors are untrusted input.** A device writes them, so they are read carefully. The fuzzer found that a configuration whose total length was under 6 made the driver read past its buffer and panic, again at every restart while the device stayed plugged in (K197, entry 260). The fix refuses it:

`usb/src/descriptor.rs:282-295`
```rust
/// Walks a configuration and everything under it. A descriptor whose
/// length is 0 or runs past the end ends the walk - a device's mistake
/// must not become a loop or a read past the buffer.
pub fn configuration(bytes: &[u8]) -> Option<Configuration> {
    let total = configuration_length(bytes)?;
    // A total shorter than the configuration's own descriptor (9 bytes)
    // is refused: cut to it, byte 5 below was out of range, and the
    // driver panicked - again at every restart, for as long as the
    // device stayed plugged in (K197, found by `ci`'s fuzzing, entry
    // 162; journal entry 260).
    if total < 9 {
        return None;
    }
```

**Keyboards: from reports to key presses.** `input::usb::BootKeyboard` keeps the last report and compares: a key in the new report and not the old one went down, the opposite came up. Releases come first, so a key that moved from one slot to another is not seen as released after it was pressed again:

`input/src/usb.rs:75-113`
```rust
    /// Feeds one report; `each(code, pressed)` for every key that went
    /// down or came up since the last - releases first, so that a key
    /// moved from one slot to another is not seen as released after it
    /// was pressed again.
    pub fn feed(&mut self, report: &[u8], mut each: impl FnMut(u16, bool)) {
        if report.len() < 8 {
            return;
        }
        let modifiers = report[0];
        let mut keys = [0u8; 6];
        keys.copy_from_slice(&report[2..8]);
        if keys.contains(&ROLL_OVER) {
            return;
        }
        for (bit, &code) in MODIFIERS.iter().enumerate() {
            let (was, is) = (self.modifiers & (1 << bit) != 0, modifiers & (1 << bit) != 0);
            if was && !is {
                each(code, false);
            }
        }
        for &usage in self.keys.iter().filter(|&&usage| usage != 0 && !keys.contains(&usage)) {
            if let Some(code) = key_code(usage) {
                each(code, false);
            }
        }
        for (bit, &code) in MODIFIERS.iter().enumerate() {
            let (was, is) = (self.modifiers & (1 << bit) != 0, modifiers & (1 << bit) != 0);
            if is && !was {
                each(code, true);
            }
        }
        for &usage in keys.iter().filter(|&&usage| usage != 0 && !self.keys.contains(&usage)) {
            if let Some(code) = key_code(usage) {
                each(code, true);
            }
        }
        self.modifiers = modifiers;
        self.keys = keys;
    }
```

`ROLL_OVER` (all slots set to 1) means "too many keys held" and says nothing about which, so it is ignored. The USB keyboard does not repeat a held key; the host does (500 ms, then 25 a second). The key codes then go through the same decoder as PS/2 keys, so layout, Shift and Ctrl behave the same.

**Sticks** (entry 089): `usb::storage` runs SCSI commands through the three BOT steps: INQUIRY, TEST UNIT READY (the first one nearly always fails with "unit attention", the stick's hello, and is asked again), READ CAPACITY, MODE SENSE (write-protected?), then READ(10)/WRITE(10), or the 16-byte forms past sector 2^32. On a stall: Reset Endpoint on the controller, CLEAR_FEATURE(ENDPOINT_HALT) on the stick, read the CSW, then REQUEST SENSE says why. Anything worse gets the **reset recovery** (the class's Bulk-Only Mass Storage Reset, then both stalls cleared). One xHCI rule shapes the code: one transfer TRB may move at most 64 KiB and must not cross a 64 KiB physical boundary, so a 128 KiB read is three TRBs, given one at a time. A stick is the system's disk only when there is no other disk.

**Hubs** (entries 260, 261): a hub is configured and its ports powered; each device behind it is enumerated with a **route string** in its slot context (a 4-bit hub port number per tier), and through the hub's **transaction translator** when it is a slow device behind a high-speed hub. The log names a place as root port then hub ports, printed from the route:

`usb/src/class.rs:666-681`
```rust
/// Where a device is, for the log: its root port, then the hub port at
/// each tier below it - "13" on the root port, "13.2" behind a hub.
#[derive(Clone, Copy)]
pub struct Place(pub u8, pub u32);

impl core::fmt::Display for Place {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "{}", self.0)?;
        let mut route = self.1;
        while route & 0xF != 0 {
            write!(f, ".{}", route & 0xF)?;
            route >>= 4;
        }
        Ok(())
    }
}
```

Implementing the `Display` trait is how a Rust type says how `{}` in a format string prints it. Hotplug behind a hub came in entry 261: a report from a hub's status-change endpoint names the ports that changed; a newly connected device is enumerated (`attach_below`), a vanished one is let go together with everything whose route starts with that port's (`detach_below`), and the change bits are always cleared, or the hub reports the port again and again. USB 3 hubs came in entry 318: the 0x2A descriptor, SET_HUB_DEPTH before the ports are powered, and USB 3's own change bits. QEMU has no USB 3 hub, so they are checked on the simulator only.

**USB as a bus** (entry 318, K78). Until then one program, `usb`, did everything: a stuck stick stalled the keyboard too, and a restart of `usb` reset the controller, so every device went away and came back. Now there are three programs:

```
                 init
   ┌──────────────┼──────────────────┐
   ▼              ▼                  ▼
  usb  ──usb.hid.link──►  usbhid       (boot keyboards and mice: keys, repeat, pointer)
 (bus:  ──usb.storage.link─► usbstorage (sticks: SCSI over BOT; the disk's driver)
  controller,                  │
  enumeration,                 └── maps the sticks' own 33-page buffer, nothing else
  hubs)
```

They speak `usb::class` messages: `Hello`/`Welcome` with a nonce (a class driver drops everything meant for its previous life), `Attached`/`Detached`, `Report` (a keyboard's report, to `usbhid`), and from `usbstorage` `Bulk`, `ClearStall` and `Reset`. The bus driver checks every bulk request against what it handed out:

`usb/src/class.rs:683-688`
```rust
/// Whether a stick's request asks only for what its class driver was
/// given: one of its bulk endpoints, inside its buffer. The bus checks
/// every `Bulk` with this before it moves a byte.
pub fn bulk_allowed(pipes: &Pipes, dci: u8, at: u32, length: u32) -> bool {
    pipes.has(dci) && (at as usize).checked_add(length as usize).is_some_and(|end| end <= crate::storage::BUFFER)
}
```

`checked_add` returns `None` instead of wrapping on overflow, so a huge `at + length` cannot sneak past the comparison. The class driver never names a control request: the two the class needs are asked for by name and built by `usb`.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Controller | xHCI only (entry 088) | UHCI/OHCI/EHCI: older PCs only |
| Keyboards | Boot protocol, through the PS/2 decoder | Report protocol: needs a HID report-descriptor parser (later). A second decoder: "two layouts to keep in step" |
| Key repeat | In the driver, 500 ms then 25 a second | In the terminal: "it would need key-up events, which the terminal bytes do not carry" |
| Interrupts | MSI, else MSI-X with the BAR cut, else polled | MSI-X first: "it cuts the BAR for no gain when MSI exists". MSI only: QEMU's `qemu-xhci` has only MSI-X and would always be polled |
| Devices plugged in at boot | Look at every port once at start, then events | Events only: QEMU drops the port events of a reset |
| Bulk transfers | One TRB in flight at a time (entry 089) | Queuing all TRBs of a 128 KiB transfer: faster, but a status could land in a data buffer by mistake |
| A transfer that never ends | Stop Endpoint, Set TR Dequeue, then reset recovery | Reset Endpoint: only for halted endpoints; the simulator panics otherwise, as the spec calls it an error |
| One program or three | Bus driver plus class drivers (entry 318) | One `usb`: a stuck stick cost the keyboard, and only one stick could be driven |
| What a class driver may reach | Its devices' endpoints and its own buffer, checked by the bus | The controller's rings and contexts |

### See it work

`make run64 RUN_USB=yes RUN_DISK=build/usb-disk.img` adds an xHCI controller, a USB keyboard and a mouse. In the log, the controller and each device; since entry 318 the keyboard is announced by its class driver as `[usbhid] port 5: keys from 0627:0001`. Typing `echo hello from usb` in the QEMU window (QEMU sends keys to the newest keyboard) prints `hello from usb`.

`make run64 RUN_DISK_BUS=usb RUN_USB=yes RUN_DISK=build/usb-disk.img` makes the run disk a USB stick; `disk` and `disk check` work through `usbstorage`.

`make usb64-test` boots six machines. From the journals and `usb-test.sh`: the PC's hub is driven (`[usb] port N: a hub (0409:55aa, full speed), 8 ports`); the `hothub` machine gets a keyboard added on hub port 3 through QEMU's monitor, which must appear as `port 5.3`, be typed on, be removed (`[usb] port 5.3: unplugged`), and the PS/2 keyboard must type again; on the stick machine, `disk stall` restarts `usbstorage` alone (`[init] usbstorage ended with code -1001 - restarting it`) while the USB keyboard goes on typing. `make stick64-test` boots *from* a USB stick. On the host, `cd usb && cargo test` runs 37 tests against the simulated controller, with simulated keyboards, mice, sticks, USB 2 hubs and a USB 3 hub.

### Read more

- [088 USB: an xHCI driver, with keyboards and mice](../docs/journal/088-usb-xhci-keyboard-mouse.md)
- [089 USB sticks: mass storage, and a stick as the system's disk](../docs/journal/089-usb-sticks.md)
- [260 The device manager's table, USB hubs, and two of the fuzzer's finds](../docs/journal/260-devices-manager.md)
- [261 Devices plugged into a USB hub while the system runs](../docs/journal/261-devices-usb-hub.md)
- [318 USB as a bus, and USB 3 hubs](../docs/journal/318-devices-usb-2.md)

---

## 12. The device manager: which driver takes which device

### The idea

Once the kernel hands out every device the same way, someone must decide which program drives which device, how much DMA memory each gets, and how many devices of a kind are driven. In Linux this is **driver matching**: each driver declares a table of IDs it supports (PCI vendor/device, or class), and the bus code calls the first driver whose table matches. In a microkernel the same decision lives in a user-space **device manager**.

### An analogy

A job centre's board: each row says "plumbers wanted: anyone with a gas licence", "electricians: these three named companies". A new arrival is matched to the first row that fits.

Where it stops being accurate: a job centre places everyone it can. TheTaaJ drives only as many devices of a kind as its clients can use (two USB controllers, four disks), and gives the rest back.

### How TheTaaJ does it

Entry 260 (K76) replaced `init`'s chain of `if`s with one table in the `devices` crate, and k76-devmgr-1 made the table data: a text file, `devices/drivers.table`, which the crate reads when it is built (`table::parse`, in a `const`) and checks (`table::check`: a row that disagrees with a driver's own DMA layout stops the build, not the boot). Each row is a driver's name, its kind, its DMA pages and what it matches; the first matching row wins, so particular rows come first:

`devices/drivers.table:71-82`
```
# Disks. blk: its virtqueue and the requests' headers (36 KiB), then
# 128 KiB for each of the 8 requests it has in flight at most (K10) -
# BLK_DMA_PAGES. A transitional disk (the legacy id, which also speaks the
# modern interface) or a modern-only one (K81): blk speaks both.
driver blk      disk 265 pci-ids 1af4 1001 1042
driver blk      disk 265 mmio 2
# ahci: the command list, received FISes and 8 command tables in a page,
# then 128 KiB for each of 8 NCQ commands (K9; ahci::layout::needed_for).
driver ahci     disk 257 pci-class 01 06 01
# nvme: admin and I/O queues, a PRP list, 128 KiB and two edge pages for
# each of 8 commands, a page for a block a write keeps part of (K8, K10).
driver nvme     disk 286 pci-class 01 08 02
```

Each row's MATCH words become one of these:

`devices/src/lib.rs:181-202`
```rust
/// How a row matches a device (`drivers.table`'s MATCH words).
#[derive(Debug, Clone, Copy)]
pub enum Match {
    /// `pci-ids`: a PCI function with this vendor, and one of these
    /// device numbers.
    PciIds(u16, table::Ids),
    /// `pci-class`: a PCI function of this class, subclass and interface.
    PciClass(u8, u8, u8),
    /// `pci-subclass`: a PCI function of this class and subclass, any
    /// interface: HD Audio controllers say 0, or 0x80 for a vendor's own
    /// (K47).
    PciSubclass(u8, u8),
    /// `pci-list`: a PCI function in a driver's own list of models
    /// (intel-display: Intel's built-in graphics, k217-kms-1).
    PciList(table::List),
    /// `mmio`: a virtio device in memory of this kind, version 1 or 2.
    Mmio(u32),
    /// `dt`: a device-tree node (AArch64's and RISC-V's boards) whose
    /// `compatible` list names this, as "vendor,device" (K76 step 2).
    /// Not virtio's own "virtio,mmio": those are matched by their kind.
    Dt(&'static str),
}
```

`devices/src/lib.rs:314-315`
```rust
/// The drivers, the more particular first: the table's rows.
pub const DRIVERS: &[Driver] = TABLE.rows();
```

`TABLE` is the parsed file, a constant: a table that does not parse, or fails a check, is a compile error. `table::Ids` holds a row's device numbers in the constant itself, so the ID lists are compiled into the binary.

How many of a kind are driven is `Kind::most()`: four inputs, one plus three disks, two cards (for two networks), one of everything else. `Taken` counts as devices are found:

`devices/src/lib.rs:421-430`
```rust
    /// Takes one device of `kind`: its number among those of its kind
    /// (0 for the first), or None if there are as many as are driven.
    pub fn take(&mut self, kind: Kind) -> Option<usize> {
        let count = &mut self.counts[kind as usize];
        if *count >= kind.most() {
            return None;
        }
        *count += 1;
        Some(*count - 1)
    }
```

`kind as usize` turns an enum variant into its position number (0 for `Disk`, 1 for `Card`, ...).

**Several disks** (entry 290, K76 with K12). Disk number 0 is the system's (the file service's). Disks 1 to 3 get their own driver, DMA memory and channel, and are registered as `install.disk`, `install.disk.2` and `install.disk.3`, for the installer. With several targets and no `--disk`, `install` writes nothing and says to choose: "guessing could erase the wrong disk". On AArch64's virtio-mmio a second disk is given back at once.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where matching lives | One table in a crate, host-tested, with a 100% coverage floor (entry 260) | Three things in `init` (an `if` chain, a `match`, a DMA table): untested, and three places to change per driver |
| Several disks | System disk plus three targets for the installer (entry 290) | One disk only: a real PC may have a second SSD or a stick |
| Several disks on one AHCI controller | Not yet: `ahci` drives the first disk | Needs a driver serving several request channels (entry 290, "still missing") |
| A separate device-manager program | Not yet: the table is in a crate `init` asks | The next step of K76 |

### See it work

On the host: `cd devices && cargo test` (5 tests: every device the boot tests give QEMU gets its driver; the host bridge, a VGA card, an EHCI controller and an unknown Intel card get none; the counts; target names). `make install64-test` (entry 290) boots with two empty NVMe disks: `install --list` shows `disk 1: 128 MiB` and `disk 2: 48 MiB`, `install` alone refuses with `2 disks to install on - say which ... nothing written`, `install --disk 1 --erase-target` installs, and afterwards every byte of disk 2 is still zero.

### Read more

- [260 The device manager's table, USB hubs, and two of the fuzzer's finds](../docs/journal/260-devices-manager.md)
- [290 Several disks, and the installer chooses among them](../docs/journal/290-devices-disks.md)

---

## 13. Sound: Intel HD Audio, the audio service, and the microphone

### The idea

Digital sound is a stream of **samples**: numbers giving the air pressure at regular times. CD quality is 44,100 samples a second (**44.1 kHz**), 16 bits each, two **channels** (stereo); one sample per channel at one moment is a **frame** (4 bytes here). A **DAC** (digital-to-analog converter) turns samples into a voltage for a speaker; an **ADC** does the reverse for a microphone.

**Intel High Definition Audio (HDA)**, in nearly every PC since 2004, splits the job in two:

- the **controller** on PCI: it moves sample data by DMA, using a **buffer descriptor list (BDL)** that describes a **ring** of buffers it reads round and round, and reports its **position** in the ring;
- one or more **codecs** on a serial link behind it: each is a tree of **nodes** (widgets): an audio function group, DACs, ADCs, mixers, selectors, and **pins** (the jacks). Software talks to codecs with **verbs** (commands such as "get parameter", "set connection select", "set amplifier gain"). Verbs travel either through two DMA rings (CORB and RIRB) or, more simply, through the **immediate command** registers.

A player must keep the ring ahead of the controller. If the program feeding it falls behind (**underrun**), the controller would play last lap's sound again.

A **mixer** lets several programs play at once: it converts each stream to one rate and channel count (**resampling**), adds them, and **clips** sums that go past the largest 16-bit value.

### An analogy

The ring is a merry-go-round of buckets; the controller empties the bucket in front of it, and the driver must refill buckets before they come round again. If the driver is late, it puts water that makes no sound (silence) in the next few, rather than letting old water pour out twice.

Where it stops being accurate: buckets do not keep a "how much is still owed" count. The driver must, so that a DRAIN ("tell me when all of my sound has played") does not wait for the silence it added.

### How TheTaaJ does it

The `hda` crate (entry 265) is in the shape of `e1000` and `nvme`: written against a `Bus` trait, tested on the host against a simulated controller and codec. One verb at a time through the immediate registers, with a time limit so that a codec that never answers is an error, not a hang:

`hda/src/lib.rs:344-360`
```rust
    /// Sends one command through the immediate interface and returns
    /// the codec's answer.
    pub fn command(&mut self, command: u32) -> Result<u32, Failure> {
        if !self.wait(COMMAND_WAIT, |bus| bus.read16(reg::ICIS) & reg::ICIS_BUSY == 0) {
            return Err(Failure::NoAnswer);
        }
        // An old answer cleared, then the command, then "send it".
        self.bus.write16(reg::ICIS, reg::ICIS_VALID);
        self.bus.write32(reg::ICOI, command);
        self.bus.write16(reg::ICIS, reg::ICIS_BUSY);
        if !self.wait(COMMAND_WAIT, |bus| bus.read16(reg::ICIS) & (reg::ICIS_BUSY | reg::ICIS_VALID) == reg::ICIS_VALID) {
            return Err(Failure::NoAnswer);
        }
        let answer = self.bus.read32(reg::ICII);
        self.bus.write16(reg::ICIS, reg::ICIS_VALID);
        Ok(answer)
    }
```

`find_output` walks the first codec's audio function group for an output pin that something is plugged into, with a DAC behind it, directly or through up to three mixers or selectors. The `Player` keeps the ring fed. Two numbers came from bugs found by recording QEMU's output and measuring it on the host: the stream starts only once 10 ticks of sound are in the ring, and a starved stream gets only 3 ticks of silence ahead of the card (a quarter of the ring, the first choice, cut a WAV file's sound with 371 ms of silence):

`hda/src/lib.rs:858-888`
```rust
    /// Reads where the controller is; starts it once something is fed;
    /// and keeps a quarter of the ring of silence ahead of it if the
    /// feeding has fallen behind.
    pub fn poll(&mut self) -> Result<(), Failure> {
        if !self.running {
            // Started once there is enough to stay ahead, or when asked
            // (a drain: no more is coming).
            let enough = u64::from((START_TICKS * self.per_tick).min(self.ring.size / 2));
            if self.ring.written == 0 || (self.ring.written < enough && !self.begun) {
                return Ok(());
            }
            self.controller.stream_run(true)?;
            self.running = true;
        }
        let position = self.controller.position()?;
        self.ring.advance(position);
        let floor = self.ring.played + u64::from((SILENCE_TICKS * self.per_tick).min(self.ring.size / 4));
        if self.ring.written < floor {
            // Starved: what was written has all been played. Silence
            // from where the controller is, so that what comes next is
            // not behind it.
            self.ring.written = self.ring.written.max(self.ring.played);
            while self.ring.written < floor {
                let at = self.ring.at() as usize;
                let piece = ((floor - self.ring.written) as usize).min(self.ring.size as usize - at);
                self.dma.zero(RING + at, piece);
                self.ring.written += piece as u64;
            }
        }
        Ok(())
    }
```

(The doc comment above `poll` still says "a quarter of the ring"; the code keeps `SILENCE_TICKS`, 3 ticks, capped at a quarter of the ring.) Another bug: a DRAIN stopped the stream as soon as the controller passed the last byte, but QEMU's codec holds an 8 KiB buffer of its own, and stopping dropped it: the end of every sound was cut off. The driver now plays 8 KiB's worth of silence, plus a tick, before it stops.

The driver `audio` polls every tick while a stream runs (no interrupt), and serves `abi::audio`: INFO, START, SAMPLES (answered once the samples are in the ring, which keeps a program at the sound's pace), DRAIN, STOP. The programs `beep` and `play` (16-bit PCM WAV files, one or two channels) are its clients.

**The microphone** (entry 292, K48): `find_input` finds an ADC with an input-capable, connected pin before it; `Recorder` has its own BDL and 64 KiB ring in the second half of the driver's DMA memory (34 pages in all). If the program takes too late, the oldest samples are given up, down to half the ring, and counted as lost, so what is recorded is never ring-old sound. The program `record FILE MS [RATE [CHANNELS]]` writes a WAV file.

**The audio service, `mixer`** (entry 292, K47). The driver played one stream, so a beep cut off another program's music. `mixer` now sits between programs and the driver and serves the name "audio" in the driver's place. Each stream is converted to 44.1 kHz stereo (straight lines between neighbouring frames for other rates), then added and clipped:

`hda/src/mix.rs:136-158`
```rust
/// A sum of frames as the card's bytes: clipped to full volume, little
/// endian, left then right.
pub fn clip(sum: (i32, i32)) -> [u8; 4] {
    let one = |x: i32| (x.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16).to_le_bytes();
    let (l, r) = (one(sum.0), one(sum.1));
    [l[0], l[1], r[0], r[1]]
}

/// `frames` frames of several streams added and clipped into `out`
/// (4 bytes a frame): each stream's next frame, or silence where one
/// has run dry. Takes them off the streams.
pub fn mix<'a>(streams: impl Iterator<Item = &'a mut VecDeque<Frame>>, frames: usize, out: &mut [u8]) {
    assert!(out.len() >= 4 * frames);
    let mut sums = alloc::vec![(0i32, 0i32); frames];
    for stream in streams {
        for (sum, frame) in sums.iter_mut().zip(stream.drain(..frames.min(stream.len()))) {
            add(sum, frame);
        }
    }
    for (n, sum) in sums.into_iter().enumerate() {
        out[4 * n..4 * n + 4].copy_from_slice(&clip(sum));
    }
}
```

The sum is kept in `i32` so that adding two loud 16-bit samples cannot overflow; `clamp` then brings it back into the `i16` range. `'a` is a **lifetime**: it says the mutable borrows of the streams handed in live at least as long as the call needs them. `VecDeque` is a double-ended queue: frames are pushed at the back as programs send them, and drained from the front as they are mixed.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Codec commands | Immediate command registers: three registers, no DMA (entry 265) | CORB/RIRB rings: need both DMA and more code; QEMU's controller and most real ones have the immediate interface |
| Interrupts | Polled every tick while playing | MSI per buffer: "would let it sleep between buffers" (still missing) |
| Starting a stream | After 10 ticks of sound, or at a drain | At the first piece fed: a file read 1 KiB at a time starved at once and got a gap of silence |
| Silence when starved | 3 ticks ahead of the card | A quarter of the ring: 371 ms gap at 22.05 kHz mono (entry 265, bug 6) |
| Several programs at once | A `mixer` service in front of the driver (entry 292) | START ending whatever played: one program's beep cut off another's music |
| Driver restarts | `audio` is started once, not watched (like `gpu`) | — |

### See it work

`make audio64-test` boots a PC with `-device intel-hda`, an output codec and a microphone codec (`hda-micro`, fed silence by QEMU), and records QEMU's output to a WAV file. It types `beep`, `beep 1000 300`, `play tone.wav`, `beep 440 3000 &` with `beep 1000 300` during it, and `record mic.wav 500`. On the host `scripts/wav-tones.py` measures the recording: 500 ms at 440 Hz, 300 ms at 1000 Hz, 250 ms at 735 Hz, each within 5% (entry 292 measured them exactly 500, 300 and 250 ms through the mixer). The driver's line ends `; in: codec 1, pin 5 to ADC 4`, the mixer says `stream N: 44100 Hz, 2 channel(s), with others playing`, and `record` says `22050 bytes, 0 lost`. To hear it yourself, run QEMU with `-audiodev pa,id=snd0 -device intel-hda -device hda-output,audiodev=snd0` added, and type `beep`. On the host: `cd hda && cargo test` (20 tests).

### Read more

- [265 Sound: an Intel HD Audio driver](../docs/journal/265-devices-audio.md)
- [292 K48's microphone and K47's audio service](../docs/journal/292-audio-2.md)

---

## 14. The virtio GPU

### The idea

A screen is a **framebuffer**: memory holding one value per pixel, which display hardware scans out to the monitor many times a second. Firmware usually sets up a simple one before the operating system starts (VESA on BIOS, GOP on UEFI). Some machines have none: QEMU with only `virtio-gpu-pci`, many cloud machines.

**virtio-gpu** is a virtual graphics card. In 2D mode the guest creates a **resource** (an image of a given size and pixel format on the host side), **attaches** guest memory as its **backing**, sets it as the **scanout** (what a display shows), and after drawing sends **TRANSFER_TO_HOST_2D** (copy this rectangle into the host's resource) and **RESOURCE_FLUSH** (show it). A command can be **fenced**: answered only when it is done.

### An analogy

Painting on your own easel, then asking a gallery assistant to copy a rectangle of it onto the wall and switch on the light over it. You may paint again only after the assistant says the copy is done.

Where it stops being accurate: a gallery has one wall per painting; virtio-gpu can have several scanouts, but TheTaaJ uses scanout 0 only.

### How TheTaaJ does it

`virtio::gpu` (host-tested) lays out the control queue's commands as the virtio 1.2 specification does. The driver `gpu` (entry 235, K123) is a modern virtio PCI device (section 8; virtio-gpu has no legacy interface, which is why entry 180 came first). The framebuffer is the start of its DMA memory. It asks the display's size, makes a 2D resource of the largest usual size that fits in its memory (B8G8R8X8, the PC framebuffers' own order), attaches the memory, shows it on scanout 0, and gives `init` a framebuffer description and the memory, exactly what the kernel gives `init` for a firmware's screen. Then it waits for the display's flushes: every flush already waiting is joined into one rectangle, copied, shown, fenced and waited for. One in flight at a time, "so the screen is shown as fast as the host shows it and no faster: what a vertical blank does for a real screen" (entry 235).

A device gets at most 2 MiB of DMA memory (`DMA_PAGES_MAX`, 512 pages), which holds 800x600 at 32 bits per pixel; so the screen is 800x600 even when the display says 1280x800.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which screen | The firmware's framebuffer if there is one; the virtio GPU otherwise | — |
| Flushes | Joined into one rectangle, one fenced flush in flight | A flush per change: the host would be asked faster than it shows |
| Handing the flush channel to the display | Attached to the screen's INFO message | A ninth startup handle: a program then started with at most eight (`abi::SPAWN_HANDLES_MAX`, bug 1 of entry 235; sixteen since K204, `desktop-3`) |
| Bigger screens | Not yet: 2 MiB per device | Raising the limit is "the kernel's and the `memory` lane's to allow" (entry 235) |

### See it work

`make screen64-test`: its third boot is QEMU with `-vga none -device virtio-gpu-pci`. `build/screen64.log.gpu` has `[gpu] virtio GPU at 00:..: a 800x600 screen`, `[display] painted the 800x600 screen from ring 3` and `[gpu] the display's first flush shown`, and QEMU's picture of the scanout is checked for the right colours. By hand: `qemu-system-x86_64 -cdrom build/image64.iso -vga none -device virtio-gpu-pci -serial stdio`.

### Read more

- [235 A virtio GPU for a screen](../docs/journal/235-virtio-gpu.md)
- [180 virtio's modern interface](../docs/journal/180-virtio-modern.md)

---

## 15. Power-off, reboot, the power button, and disks told before the power goes

### The idea

On a PC, switching off and the power button belong to **ACPI** (Advanced Configuration and Power Interface). The firmware leaves tables in memory. The **FADT** (fixed ACPI description table) has fixed fields: which I/O ports are the **PM1 control** and **PM1 event** registers, the **SMI command** port, the **reset register**, and the **SCI** (ACPI's interrupt) line. The **DSDT** holds **AML**, a byte code the firmware writes, describing everything that is not fixed.

ACPI defines sleep states S0 (running) to S5 ("soft off"). To enter S5, software writes a **SLP_TYP** value into bits 10-12 of PM1 control together with **SLP_EN** (bit 13). The catch: each chipset numbers its states differently, and the number is in the DSDT, as the AML object `\_S5`. Before that, the machine must be in **ACPI mode** (SCI_EN set), handed over from the firmware's System Management Mode by writing a value to the SMI command port.

The **power button** is a *fixed event*: bit 8 of PM1 status, which raises the SCI once its enable bit is set. Status bits are **write-1-to-clear**: writing a 1 clears that bit, writing 0 changes nothing.

On AArch64 there are no ports: the firmware interface **PSCI** has SYSTEM_OFF and SYSTEM_RESET, called with `hvc` or `smc`, which user mode may not execute.

An orderly shutdown also means telling the disks. An NVMe SSD keeps its flash mapping tables in its own RAM; switched off untold it counts an "unsafe shutdown" and rebuilds them at the next start. NVMe's answer is the **shutdown notification** (CC.SHN). A spinning SATA disk switched off untold lands its heads where they are; ATA's answer is **STANDBY IMMEDIATE**. Both need a **cache flush** first.

### An analogy

Closing a shop at night: first lock the front door (no new customers), let the till finish its last sale, tell the stockroom to put everything away, and only then switch off the lights at the main switch, whose label is written in a language only the landlord's manual explains.

Where it stops being accurate: a shop's main switch has one label. On a PC the meaning of the switch value differs per chipset, and the manual (AML) can be arbitrary code, which is why it is read in a program that may crash, not in the kernel.

### How TheTaaJ does it

The kernel reads only the FADT and hands on exactly the ports it names, plus the DSDT as read-only memory:

`kernel/kernel64/src/power.rs:1-25`
```rust
//! Switching the machine off and resetting it: what the kernel hands on.
//!
//! The kernel does not switch the machine off itself. It finds out how
//! this machine is switched off, and gives exactly that - and nothing
//! more - to init, which gives it to a program, `power`, that does it
//! when init asks. The same pattern as a disk: the kernel knows where
//! the controls are, a program in user space knows what to do with them.
//!
//! On a PC the controls are ACPI's: I/O ports, named by the FADT, and
//! values to write to them, in the DSDT. The values are AML - ACPI's
//! byte code, which the firmware writes and which may be anything - so
//! they are `power`'s to read, not the kernel's: a mistake in reading
//! them costs a crashed program, not a crashed kernel. The kernel reads
//! only the FADT (fixed fields, like the MADT it already reads), and
//! hands on: the DSDT as read-only memory, and a handle to each port
//! the FADT names for this - the PM1 control registers, the SMI command
//! port (which switches the chipset into ACPI mode), and the reset
//! register (or 0xCF9, the PC's reset control register, if the FADT
//! names none). `power` cannot touch any other port.
//!
//! On AArch64 the controls are PSCI calls, SYSTEM_OFF and SYSTEM_RESET,
//! and only exception level 1 can make them (`hvc` and `smc` are not
//! allowed at level 0). So the kernel hands on a power handle, which
//! lets its holder make those two calls and nothing else
//! (abi::call::POWER).
```

The `acpi` crate (host-tested against a simulated chipset that asserts SLP_EN never comes before ACPI mode) reads `\_S5` by a byte scan and a small decoder (`acpi::sleep_type`), not a full AML interpreter, and does the sequence:

`acpi/src/lib.rs:254-274`
```rust
/// Switches the machine off: sleep state S5, with `types` from
/// `sleep_type(dsdt, 5)`. Returns only if it did not work.
pub fn switch_off(ports: &mut impl Ports, controls: &Controls, types: (u8, u8)) -> &'static str {
    if let Err(why) = enable_acpi_mode(ports, controls) {
        return why;
    }
    // SLP_TYP first, with every other bit as it was; then SLP_EN with
    // it, PM1a then PM1b - the second write is the one that acts.
    let registers = [(controls.pm1a_control, types.0), (controls.pm1b_control, types.1)];
    let mut values = [0u16; 2];
    for (value, &(port, kind)) in values.iter_mut().zip(&registers).filter(|(_, &(port, _))| port != 0) {
        let old = ports.read16(port) & !(pm1::SLEEP_TYPE_MASK | pm1::SLEEP_ENABLE);
        *value = old | u16::from(kind & 0x7) << pm1::SLEEP_TYPE_SHIFT;
        ports.write16(port, *value);
    }
    for (value, &(port, _)) in values.iter().zip(&registers).filter(|(_, &(port, _))| port != 0) {
        ports.write16(port, value | pm1::SLEEP_ENABLE);
    }
    wait_out(ports);
    "the machine is still on after SLP_EN"
}
```

`zip` walks two sequences in step; `filter` skips a PM1b register the machine does not have (port 0). Reset is one byte to one port: the FADT's reset register, or `0xCF9 <- 0x06`.

**The power button** (entry 264, K15) needed the x86 kernel's first wired device line (the SCI, ISA IRQ 9 on QEMU, level-triggered, switched off in the handler and on again by `rearm`, as in section 4). `power` arms the button at start and reads it after each SCI:

`acpi/src/lib.rs:78-102`
```rust
/// Lets the power button raise the SCI (K15): any old press forgotten
/// (PWRBTN_STS written 1), then PWRBTN_EN set, the other enables kept.
/// The machine must be in ACPI mode (`enable_acpi_mode`) for the SCI
/// to reach the operating system rather than the firmware.
pub fn arm_power_button(ports: &mut impl Ports, events: &Events) {
    for block in events.blocks() {
        ports.write16(events.status(block), pm1::POWER_BUTTON);
        let enabled = ports.read16(events.enable(block));
        ports.write16(events.enable(block), enabled | pm1::POWER_BUTTON);
    }
}

/// After an SCI: whether the power button was pressed. If so the press
/// is cleared (only its bit written: writing 1 to another would clear
/// that one's event too, which is not ours to take).
pub fn power_button_pressed(ports: &mut impl Ports, events: &Events) -> bool {
    let mut pressed = false;
    for block in events.blocks() {
        if ports.read16(events.status(block)) & pm1::POWER_BUTTON != 0 {
            ports.write16(events.status(block), pm1::POWER_BUTTON);
            pressed = true;
        }
    }
    pressed
}
```

`power` tells `init` "BUTTON", and `init` does exactly what `poweroff` does.

**The orderly shutdown** in `init`. Entry 086 stopped services in a hand-written order; since K149 it is the reverse of the order they started in, with each service's file saying what it must finish first: the file service is pinged so it is between two requests, and the disk's driver is sent `block::SHUT_DOWN` (entry 262):

`user/src/bin/init.rs:2675-2708`
```rust
/// Switches off or resets (K149): every service stopped in the reverse
/// of the order it started in - so each is stopped before what it
/// depends on: the shell before the files, the file service before the
/// disk's driver, the registry last. Before each is stopped, what its
/// file says it must finish: the file service between two requests,
/// the disk's driver told to write its cache and that the power is
/// going (K8). Each is given 2 s to end. Then power is asked.
fn shut_down(services: &mut [Service], action: u8, power: Handle) {
    let what = if action == abi::power::OFF { "switching off" } else { "resetting" };
    println!("[init] {what}: stopping the services");
    audit(&alloc::format!("init: {what}"));
    for service in services.iter_mut().rev() {
        // power switches off; it is not stopped.
        if service.given_up || service.file.stays {
            continue;
        }
        let mut between = true;
        for &(step, on) in &service.finish {
            match step {
                servicefile::Finish::BetweenRequests(_) => between &= between_requests(on),
                servicefile::Finish::ShutDown(_) => println!("[init] the disk: {}", disk_shut_down(on)),
            }
        }
        let _ = taaj::kill(service.process);
        let ended = matches!(taaj::object_wait_until(&[service.process], taaj::ticks() + 200), Ok(Some(_)));
        let _ = taaj::close(service.process);
        service.given_up = true; // never restarted: nothing watches any more
        println!(
            "[init] stopped {}{}{}",
            service.name,
            if between { "" } else { " (it did not answer first)" },
            if ended { "" } else { " (it did not end within 2 s)" }
        );
    }
```

`.rev()` iterates the services backwards. The disk drivers answer SHUT_DOWN differently: `blk` and `usbstorage` flush (the default in `block_service::Device`); `nvme` flushes, sets CC.SHN to "normal shutdown" and waits up to 10 s for CSTS.SHST to say "done"; `ahci` sends FLUSH CACHE then STANDBY IMMEDIATE:

`nvme/src/lib.rs:1438-1452`
```rust
    /// Before the power goes (K8): a flush, then CC.SHN "normal
    /// shutdown", and a wait until CSTS.SHST says it is done - the
    /// controller has saved what it keeps in its own memory. The
    /// standard gives no limit but RTD3E; ten seconds, as Linux's
    /// default. A request after this starts the controller again.
    pub fn shut_down(&mut self) -> Result<(), &'static str> {
        self.flush().map_err(|_| "the flush before shutting down failed")?;
        let config = self.bus.read(reg::CC);
        self.bus.write(reg::CC, (config & !reg::CC_SHUTDOWN) | reg::CC_SHUTDOWN_NORMAL);
        self.shut = true;
        if !self.wait(SHUTDOWN_WAIT, |bus| bus.read(reg::CSTS) & reg::CSTS_SHUTDOWN == reg::CSTS_SHUTDOWN_DONE) {
            return Err("the controller did not say its shutdown was done");
        }
        Ok(())
    }
```

`map_err` changes the error inside a `Result` into another one, so `?` can return it. A request after `shut_down` wakes the controller again (`awake`), so a shutdown not followed by the power going loses nothing. If `power` fails, `init` says "the services are stopped: it is safe to switch the machine off by hand" rather than restarting everything.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where AML is read | `power`, in ring 3 (entry 086) | In the kernel: "AML is firmware-written byte code, the riskiest input there is" |
| What the kernel reads | The FADT only, to know which ports to hand on | Handing `power` all I/O ports: "it could then touch the disk controller or the PIC" |
| AML support | One named constant, `\_S5`, by byte scan | A full interpreter (ACPICA is about 150,000 lines): needed later for battery and lid |
| AArch64 | A power handle and the POWER call (PSCI) | The kernel deciding by itself: "then any process could ask the kernel" |
| The power button | A fixed PM1 event and the SCI (entry 264) | Waiting for an AML interpreter: the button needs none |
| Telling the disk | `block::SHUT_DOWN` after fs has stopped, up to 11 s (entry 262) | Stopping the driver untold: unsafe-shutdown counts on SSDs, emergency head unloads on spinning disks, writes after the last commit (logd's) left in the cache |
| A failed switch-off | Say so, leave the services stopped | Restarting everything: "the user asked for the machine to stop" |

### See it work

On TheTaaJ (`make run64 RUN_DISK=build/power-disk.img`, from entry 086): `write note before-off`, then `poweroff`. The log shows `[init] switching off: stopping the services`, `[init] stopped ...` for each service, `[init] the disk: shut down`, and last `[power] switching off: sleep type 0/0 into PM1 control (ACPI S5)`; QEMU closes by itself. `reboot` restarts the machine. To press the power button by hand: in QEMU's monitor (Ctrl-A C on the serial console) type `system_powerdown`.

`make power64-test` boots six PCs; `power-test.sh` requires on `pc-button` the lines `[power] the power button was pressed - telling init` and `[init] the power button was pressed: switching off`. `make aarch64-power-test` does the same on AArch64 with PSCI. `make nvme64-test` requires on the q35 `[nvme] shut down: the controller has saved its state` and `[init] the disk: shut down`. On the host: `cd acpi && cargo test` ends `test result: ok. 10 passed`.

### Read more

- [086 Power-off and reboot: ACPI in user space, and an orderly shutdown](../docs/journal/086-poweroff-and-reboot.md)
- [262 Disks told before the power goes, and NVMe disks of 4 KiB blocks](../docs/journal/262-devices-storage.md)
- [264 The power button](../docs/journal/264-devices-acpi.md)

---

## 16. Drivers killed mid-I/O, restarted, and files while the disk driver is stopped as hung

### The idea

A system that restarts crashed drivers must answer the question a user asks after a crash: *was anything lost that the system said was saved?* An idle driver restarting is easy. The dangerous moment is a driver dying in the middle of a write: half of a multi-sector write may be on the disk, a superblock may be **torn** (part old, part new), and the client gets no answer.

The guarantees come from two layers:

- the **driver layer**: a new driver resets the device, takes the same channels and DMA memory, and serves on; a request in flight when the old one died gets no answer, and its reply channel closes, so the client is told;
- the **file system layer**: a change is answered only after it is **committed** (copy-on-write, the disk's cache flushed), so an answered change survives any later crash; an unanswered one is tried again. Plain writes are the exception since write-batch-1: answered at once, they are committed with the next change, an fsync, or within 50 ms, and a crash before that loses the last of them whole (see [10-storage-and-file-systems](10-storage-and-file-systems.md)).

A **watchdog** finds drivers that hang instead of crash: `init` asks each disk driver INFO every second and stops one that has not answered for 2 s ([08-services-and-supervision](08-services-and-supervision.md)).

### An analogy

A cashier faints in the middle of counting change. The supervisor sits a new cashier at the same till. Every receipt already handed out is honoured; a customer who got no receipt simply pays again.

Where it stops being accurate: a till does not keep half a transaction. A disk can: the first half of an 8-sector write may be there. That is exactly why the test tears writes on purpose.

### How TheTaaJ does it

**Dying on purpose** (entry 160, K82). Two test requests in the shared driver code: `abi::block::CRASH N` (`disk crash N` in the shell: die in the Nth write from now) and, since entry 174, `CRASH_AT` (`disk crash at SECTOR`: die in the next write that covers that sector, whoever's). The driver writes half of a WRITE_MANY's sectors, then faults on purpose, so the kernel kills it as it would a buggy one (exit code -1000):

`user/src/block_service.rs:273-297`
```rust
/// The write the driver dies in: the first half of a WRITE_MANY's
/// sectors written (none of a one-sector WRITE), then the driver faults
/// - no answer, the request half done, as when a driver is killed
/// mid-I/O. init restarts it; the client is told the driver stopped
/// (its reply channel closes).
fn die_mid_write(device: &mut impl Device, name: &str, request: &[u8], lent: Option<Handle>) -> ! {
    let op = request.first().copied();
    if let (Some(block::WRITE_MANY), Some(lent), true) = (op, lent, request.len() == block::MANY_REQUEST_SIZE) {
        let sector = u64::from_le_bytes(request[1..9].try_into().unwrap_or([0; 8]));
        let count = u32::from_le_bytes(request[9..13].try_into().unwrap_or([0; 4]));
        let written = count / 2;
        if written > 0 {
            let _ = transfer_many(device, true, sector, written, lent);
        }
        println!("[{name}] dying mid-write, as asked: {written} of {count} sectors from sector {sector} written");
    } else {
        println!("[{name}] dying mid-write, as asked: a one-sector write, not written");
    }
    // SAFETY: none - this is the test: a driver that faults with a
    // request half done. Address 0 is never mapped.
    unsafe { core::ptr::read_volatile(core::ptr::null::<u8>()) };
    loop {
        crate::yield_now();
    }
}
```

The return type `!` ("never") says the function does not return. Both requests are accepted on the read-only channel too: they change no data themselves, "so whoever may look may ask" (entry 160).

**Why at a place, not a count** (entry 174). Once logd started writing the system log to disk in the background, "the Nth write from now" might be logd's, and the torn superblock the test was built for happened only on some runs. TaajFS keeps two superblock slots, in sector 0 and sector 8, written in turn; `kill-test.sh` now uses `disk crash at 0`, `disk crash 17`, `disk crash at 8`, and checks that the deaths landed on sectors 0 and 8:

```
[blk] dying mid-write, as asked: 4 of 8 sectors from sector 0 written
[blk] dying mid-write, as asked: 4 of 8 sectors from sector 5536 written
[blk] dying mid-write, as asked: 4 of 8 sectors from sector 8 written
```

Between deaths, `killcheck write SET 12` writes twelve 8 KiB files, each made from its name so a file with another's bytes, or half old and half new, is told apart, and prints each write the file service acknowledged. After the machine is off, the host reads every acknowledged file from the disk image (`tfstool get`) and compares byte for byte. The network card is tested the same way (`niccheck crash 200` during two 1 MiB downloads; TCP resends what was lost).

**Files while the disk driver is stopped as hung** (entry 328, K186). Entry 117 once saw wrong file times and a missing file after `init` stopped `blk` as hung during a large write. The new test stalls the driver on purpose while the file service has requests waiting: `with files killcheck times t 400 &`, then, once file t20 is acknowledged, `disk stall 3` (the driver answers nothing for 3 s; `init` stops it at 2 s and starts another). Every file and every nanosecond time must be right. It found nothing wrong: group commits (answers only after the commit is on disk) and the file service's hold on open files across a restart had already closed what entry 117 saw. On x86_64, 234 files were acknowledged before the stall and 154 after, with 1 tried again.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How a driver dies in the test | A fault, not an exit: killed by the kernel like a buggy driver | A clean exit: not what a crash is |
| Where it dies | At a sector (0 and 8, the two superblock slots) and at a count (entry 174) | A count only: since logd, "where each death lands now depends on when logd writes" |
| What counts as "not lost" | Every write the file service acknowledged, read back from the image on the host | Reading back in the running system only: "a driver that kept written data in memory ... would pass every read-back" (entry 059) |
| Hung driver test | `disk stall 3` mid-write, 400 timed files (entry 328) | Waiting for a slow host to provoke it: test disks are `cache=unsafe`, so it never happened |

### See it work

`make kill64-test` (about 101 s, entry 160): five PCs at once. `kill-test.sh` prints, per disk driver:

```
blk: killed mid-write 3 times and restarted; 36 writes acked, 3 tried again; all on the disk as written
```

and the same for `ahci`, `nvme` and `usb` (the stick, served by `usbstorage` since entry 318), then `net: nic killed mid-send and restarted while a download was under way; it and the next arrived whole (1048576 bytes each)`.

By hand on TheTaaJ with a disk (`make run64`): `disk crash at 0`, then `with files killcheck write x 3`: the driver dies in the first commit's write to sector 0, `init` restarts it, and killcheck tries that file again and has all three acknowledged. For the hung driver: `with files killcheck times t 50 &`, then at once `disk stall 3`; you should see `disk: the driver will answer nothing for 3 s`, `[init] blk has not answered for 2 s - stopping it`, and then `with files killcheck check-times t 50` says `killcheck: 50 files of t, all as written, each with its time`. Automated: `make stall64-test aarch64-stall-test`.

### Read more

- [160 Drivers killed mid-I/O](../docs/journal/160-kill-drivers.md)
- [172 Bus mastering tied to a handle](../docs/journal/172-bus-master.md) (first saw the kill points move)
- [174 The kill test's deaths at fixed places again](../docs/journal/174-kill-points.md)
- [328 Files while the disk's driver is stopped as hung](../docs/journal/328-services-7.md)

---

## 17. Byte order in device structures

### The idea

A number wider than a byte is stored in memory either **little-endian** (lowest byte first: x86, ARM as TheTaaJ runs it) or **big-endian** (highest byte first: s390x, big-endian PowerPC). A device specification fixes the order of its structures regardless of the CPU. PCI registers, virtio's modern rings, NVMe commands, xHCI TRBs, AHCI and e1000 registers are all little-endian. Code that reads a device's number in "the CPU's own order" is right on every little-endian machine and wrong on the first big-endian one, and no test on a little-endian machine can show it.

One exception: virtio's **legacy** interface uses the guest CPU's own order, so a legacy queue must *not* be converted.

### An analogy

Writing dates as day-month-year or month-day-year. Within one country nobody notices which they use; the first letter abroad arrives on the wrong day.

Where it stops being accurate: a date's order is a convention between people. A device's is fixed in silicon; only the software side can adapt.

### How TheTaaJ does it

Entry 232 (K163) read every native-order access in the kernel, the crates and the drivers, then ran every crate's tests **as a big-endian CPU** under Miri, Rust's interpreter: `cargo +nightly miri test --target s390x-unknown-linux-gnu`. Before the fixes, 12 of nvme's 14 tests and 21 of usb's 25 failed there. Now every field goes through `to_le`/`from_le` (on a little-endian CPU both compile to nothing), and the virtio queue knows which interface it serves:

`virtio/src/lib.rs:970-983`
```rust
    // Volatile: the device reads and writes this memory behind the
    // compiler's back.
    // In the device's byte order (`little_endian`), every field.
    fn write16(&mut self, offset: usize, value: u16) {
        let value = if self.little_endian { value.to_le() } else { value };
        // SAFETY: `new`'s contract; every offset is inside the layout.
        unsafe { (self.base.add(offset) as *mut u16).write_volatile(value) }
    }

    fn read16(&self, offset: usize) -> u16 {
        // SAFETY: as for write16.
        let value = unsafe { (self.base.add(offset) as *const u16).read_volatile() };
        if self.little_endian { u16::from_le(value) } else { value }
    }
```

`Queue::new` is for a legacy device (CPU order), `Queue::modern` for a modern one (little-endian). The block request header follows the device too:

`virtio/src/lib.rs:382-392`
```rust
    /// The header, in the device's byte order: little-endian for one
    /// that speaks the modern interface, the CPU's own for a legacy one
    /// (K163) - the same on a little-endian CPU.
    pub fn header(kind: u32, sector: u64, little_endian: bool) -> [u8; HEADER_SIZE] {
        let mut header = [0u8; HEADER_SIZE];
        let (kind, sector) = if little_endian { (kind.to_le_bytes(), sector.to_le_bytes()) } else { (kind.to_ne_bytes(), sector.to_ne_bytes()) };
        header[0..4].copy_from_slice(&kind);
        // 4..8 reserved
        header[8..16].copy_from_slice(&sector);
        header
    }
```

`to_ne_bytes` is "native-endian": the CPU's own order. An interesting failure: virtio's tests had passed as s390x *before* the fixes, because the simulated device read the rings as wrongly as the driver wrote them. A new test checks a modern queue's rings byte by byte.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When to fix byte order | Now, with a big-endian run in the test suite (entry 232) | When a big-endian port arrives: "years of code later" |
| How to test it | Miri as s390x: no cross compiler, no emulator | A big-endian QEMU machine: a whole port first |
| Miri's other checks | Off (stacked borrows, validity) | On: "they ask about something else and make it ten times slower" |
| Legacy virtio | CPU order (as its specification says) | Little-endian everywhere: wrong for legacy devices on a big-endian CPU |

### See it work

On the host: `make -j12 bigendian-test` (about 314 s, entry 232) prints `bigendian-test passed: every crate's tests as s390x`, or `skipped` on a machine without nightly Rust and Miri. For one crate: `cd nvme && MIRIFLAGS="-Zmiri-disable-stacked-borrows -Zmiri-disable-validation" cargo +nightly miri test --target s390x-unknown-linux-gnu`.

### Read more

- [232 Byte order: every device's structures little-endian, and a big-endian CPU to prove it](../docs/journal/232-byte-order.md)

---

## Summary

- Every driver in TheTaaJ is an ordinary ring-3 program, supervised and restarted by `init`; most of its logic is in a crate tested on the host against a simulated device.
- The kernel knows buses, not devices. It finds PCI functions (configuration space, BARs sized once at boot, capabilities walked with a bound) and virtio-mmio places, and hands each to `init` with a **device handle**.
- A driver asks its handle for a BAR (cut short of any MSI-X table), an interrupt (MSI-X, MSI or a wired line, kept for good across restarts), and bus mastering. `init` asks for its DMA memory and keeps it across restarts.
- An interrupt is a counter a driver waits on. Level-triggered wired lines are switched off in the handler and re-armed when the driver waits again; MSI and MSI-X need no acknowledgement.
- DMA memory is contiguous, with a known physical address; volatile accesses and fences order what the device sees. On non-coherent AArch64 boards it is mapped uncached.
- DMA is on only while a driver holds a bus-master handle; with VT-d each device reaches only the memory given to it, and `DMA_MAP` can lend a program's own pages until the handle closes.
- virtio (legacy, modern, mmio) is driven by one `blk` and one `nic` through a `Transport`; the virtqueue is descriptors plus available and used rings.
- Disks: `blk`, `ahci` (with NCQ) and `nvme` (several queues, 4 KiB blocks served as sectors) all serve `abi::block` through `taaj::block_service`, with up to 8 requests in flight.
- The e1000 driver shares `taaj::nic_service` with `nic`; USB is a bus driver (`usb`) plus class drivers (`usbhid`, `usbstorage`), with hubs, hotplug and USB 3 hubs.
- The `devices` crate's table matches drivers to devices; HDA sound goes through a `mixer`; a virtio GPU gives a screen where firmware gave none.
- Power-off, reboot and the power button run in user space from the FADT's ports; disks are flushed and told before the power goes.
- Kill tests tear writes on purpose and prove every acknowledged write is on the disk; a big-endian test run keeps every device structure in its specified byte order.

## Glossary

- **ACPI**: the PC firmware's tables and conventions for power and configuration.
- **ADC / DAC**: converters from analog to digital (microphone) and back (speaker).
- **AHCI**: Intel's standard interface for SATA controllers.
- **AML**: ACPI's byte code, written by the firmware, in the DSDT.
- **BAR**: base address register; where a PCI function's registers are.
- **BDL**: buffer descriptor list; the ring of buffers an HDA stream plays.
- **Bulk-Only Transport (BOT)**: how USB sticks carry SCSI commands (CBW, data, CSW).
- **Bus mastering**: a PCI device's permission to do DMA.
- **CBW / CSW**: command block wrapper and command status wrapper of BOT.
- **Class code**: three bytes in configuration space saying what kind of device a function is.
- **Codec**: in HDA, the chip with DACs, ADCs and pins behind the controller.
- **Configuration space**: the 256 (or 4096) bytes of registers every PCI function has.
- **Cycle bit**: the bit in an xHCI TRB that says whose turn it is.
- **Descriptor**: an entry in a ring that names a buffer (virtio, e1000) or a USB device's self-description.
- **Device handle**: TheTaaJ's kernel object through which a driver asks for its device's resources.
- **Device tree**: a firmware-supplied description of where devices are, used on AArch64.
- **DMA**: a device reading and writing memory by itself.
- **Doorbell**: a register written to say "there is new work on this queue".
- **DSDT / FADT**: ACPI tables: AML definitions, and fixed hardware fields.
- **ECAM**: PCI Express configuration space mapped into memory.
- **Edge / level-triggered**: an interrupt signalled once at a rise, or held while the device needs attention.
- **Enumeration**: the steps a USB host takes to address and configure a new device.
- **FIS**: frame information structure, the packet SATA commands travel in.
- **GIC / ITS / LPI**: ARM's interrupt controller; its translation service for messages; the interrupts it raises.
- **HBA**: host bus adapter, the SATA controller in AHCI's terms.
- **HID boot protocol**: the simple fixed report format of USB keyboards and mice.
- **IOMMU (VT-d)**: page tables for devices, confining their DMA.
- **MDTS**: the most data one NVMe command may move.
- **MMIO**: device registers reached through memory addresses.
- **MSI / MSI-X**: interrupts sent as memory writes; MSI-X with a table of many entries.
- **Namespace**: a part of an NVMe controller's storage, seen as one disk.
- **NCQ**: native command queueing; up to 32 SATA commands in flight.
- **Phase bit**: the bit in an NVMe completion that says which lap it was written on.
- **PRP / PRD**: NVMe's and AHCI's ways of naming the physical pages of a transfer.
- **PSCI**: ARM firmware calls, including SYSTEM_OFF and SYSTEM_RESET.
- **Queue pair (SQ/CQ)**: NVMe's submission and completion rings.
- **Requester ID**: bus, device and function packed in 16 bits; how a device is named on the bus.
- **Route string**: the hub port numbers from root to a USB device behind hubs.
- **SCI**: ACPI's interrupt, raised for events such as the power button.
- **Scanout / resource**: in virtio-gpu, what a display shows and the image behind it.
- **TRB**: transfer request block, xHCI's 16-byte ring entry.
- **Virtqueue**: virtio's descriptor table plus available and used rings.
- **virtio (legacy / modern / mmio)**: the standard virtual-device interface, its two generations, and its memory-mapped transport.
- **Volatile access / fence**: an access the compiler must not remove or reorder; a barrier no access may cross.
- **xHCI**: the USB host controller interface on all current PCs.
