# The DDK (ddk-1): third-party drivers for TheTaaJ

*Design note · MaK-WSL, 2027-01-01, branch `ddk-1` (on `sdk-1`, unmerged). Written before any code; the review rounds are listed at the end.*

## Why

Every driver of TheTaaJ today is a program in this tree (`user/src/bin`), named in a table compiled into init (`devices/drivers.table`) and built into the kernel's image. A developer outside the project cannot write one: there is no way to hand a device to a program that is not the system's, and no kit to write it with.

A driver is already an ordinary program (documentation/09-drivers-and-devices.md, section 1): it holds handles to its own device only - its registers (a BAR, cut short of any MSI-X table), its interrupt (a counter it waits on), its DMA memory - and is restarted by a supervisor when it dies. The DDK makes that path open to others, **without giving a third-party driver anything the system's own drivers could not be trusted with less**:

1. an OS part: a **packaged-driver manager** (`drivers`, a service) that matches devices no built-in driver takes with drivers shipped in signed packages, starts them with exactly their device's handles, supervises and restarts them, and connects clients to them;
2. a **driver-facing library**, `taaj-ddk` (Rust, no_std), version **0.1 - unstable**;
3. the **tools**: `taaj-sdk driver new | build | package | sign | run | test`, in the SDK's tarball;
4. the **must-pass harness**: `taaj-sdk driver test`, boots that put any driver through a kill mid-I/O, a hung device, a device that lies, an emulated unplug and the escape probes;
5. a guide, `docs/ddk.md`: "write your first driver", taking QEMU's virtio entropy device to a working, restartable driver (`vrng`) with a small client (`vrng-read`). TheTaaJ has no driver for this device (`devices/drivers.table` has none for 1af4:1005/1044), so the guide's driver is new and real.

## How it ships: part of the SDK

`taaj-sdk driver ...`, in the same tarball as the app SDK, not a separate `ddk/` kit. Why:

- a driver **is** a package's program: the same key (`taaj-sdk key`), the same `pkgtool pack`, the same signed `/system`, the same image and QEMU runner. A second kit would copy all of it, or depend on the first;
- one pinned Rust, one sysroot, one `VERSION`. The DDK's own version is a line of its own there (`ddk 0.1`), so the app SDK's promise (1.x) and the DDK's lack of one (0.x) are never confused;
- the DDK's crate ships beside the facade: `rust/ddk/` (the crate a driver names), with what it needs in `rust/crates/` (the crates already shipped, plus `virtio`).

## Where a packaged driver runs, and who starts it

```
 kernel                 init                           drivers (service)                 the driver (package)
 ------                 ----                           -----------------                 --------------------
 finds PCI functions -> built-in table (drivers.table)  reads /system/drivers/*.driver    reads its START message
 device handle each     takes the ones it knows;   ->   matches the devices it was sent;  on standard input: its
                        sends every OTHER function      checks the IOMMU confines each;    device, DMA memory,
                        (class allow-list below) to     asks DMA memory (kept);            requests channel
                        `drivers` with a handle         starts /system/bin/NAME (signed)   serves clients
                        without WRITE                   with those handles only;
                                                        restarts it; connects clients
```

- **init** keeps its table and its drivers as they are. A PCI function **no row of `drivers.table` matches** (`devices::for_pci` is None), whose class is on the allow-list below, is sent to `drivers` on `drivers.devices` (as i2chid's controllers are sent to it: drained and sent again before each start), with a copy of its device handle with READ, DUPLICATE and TRANSFER - **without the WRITE right** (below) - and never routed: init calls `ROUTE` only for the devices of its own drivers, so a packaged driver has MSI or MSI-X, never a wired line (which is shared with other devices, and held masked by a driver that does not wait). A function a row matches - used, or given back for its kind's count - is never sent: a system disk, card or controller is never a third party's.
- **`drivers`** (`user/src/bin/drivers.rs`, `user/services/drivers.service`) is a system program built into the kernel's image (x86_64 only in 0.x, below), started by init after `packages`, restarted by init like any service. It holds the clients' channel (`drivers` in the registry), the administrator's (`drivers.admin`), its crash record and hold (K146/K148, `grant crashes read write` then `grant hold send receive`: what it keeps across its own restarts) and the names it needs to start programs from `/system` (`init files packages`).
- **The driver** is a package's program, `/system/bin/NAME`, started through init by a start path of its own, `taaj::start::start_driver(NAME, PROGRAM-SHA256, DECLARATION-SHA256, arguments, given)` (new): **not** `taaj::start`'s by name, which looks in `/` and `/bin` before `/system/bin` and starts what it finds there unchecked (the first review's B1), nor by the path `/system/bin/NAME`, which is read through the disk's own files, whose `/system` may say anything of itself. `start_driver` reads `/system/bin/NAME` and its `taaj:grants` through the **packages service** alone, seals the image, hashes it, and starts it only if the hash is the one its package signed **and** the one the caller expects (the declaration's), in one step - so a package changed in between is a refusal, not a race. The driver is started with **no names** (no registry: no files, no network, no windows, nothing), the right to write the kernel's log, and one channel as its standard input, on which `drivers` sends it its device and its end of a control channel for the pings (standard input comes with RECEIVE only, so it cannot carry a PONG; and an end cannot travel through its own channel).

### The declaration: `drivers/NAME.driver`

In the driver's package (so signed with it, and shown in `/system/drivers/`; `drivers` reads it through the packages service alone, `taaj::start::packages_view`: the service's channel as a confined root (`Files::confined`), so neither the disk's own `/system` nor a file a package's symbolic link leads to outside `/system` is ever read - a link is followed by the client from its namespace's root, and a view with the disk under it would have let a signed package's link `bin/NAME -> /tmp/x` name a file anyone may write; the program is read the same way), written by `taaj-sdk driver package` from `taaj-driver.toml`:

```
# vrng: written by taaj-sdk
driver vrng
program-sha256 3b5c...(64 hex digits)
match pci-ids 1af4 1044
dma 4
timeout 1
test 10 20
```

| Line | Meaning |
|---|---|
| `driver NAME` | the program `/system/bin/NAME`; must be the file's own name |
| `program-sha256 HEX` | the SHA-256 of the program's bytes: `drivers` starts it only if the hash its package signed (`taaj:grants`) is this one: the declaration names exactly the bytes its author built |
| `match ...` | one to four lines, the device table's words: `pci-ids VENDOR DEVICE...` (at most 8 devices), `pci-class C S I`, `pci-subclass C S` |
| `dma PAGES` | DMA memory asked by `drivers` for each device, 1 to 64 pages (256 KiB) in 0.x |
| `timeout S` | the longest, in seconds (1-10), a request may take when the device answers: the harness's bound for "hung", and the watchdog's patience is three times it |
| `test HEX...` | the bytes of a request the harness sends again and again (it must be safe to repeat) |

**The program's own package must say it is a driver**: its manifest - the text signed with it, which `taaj:grants` gives beside its hash - must hold the line `# taaj-ddk driver NAME DECLARATION-SHA256` - the SHA-256 of the declaration's bytes (a comment to `servicefile::manifest`, so nothing else reads it). A hash is public: without this, a declaration in package A could make package B's program a driver (the first review's S4); with only the name, A's declaration could still point B's consenting driver at devices, DMA and tests of A's choosing (the second review's SF3). With the declaration's hash, B's publisher chose exactly that declaration. No cycle: neither file's hash covers the manifest. `taaj-sdk driver package` writes the line.

A device is offered to the declarations in name order; the first that matches takes it. Two drivers never share a device; at most 8 devices are driven by packages.

### What a third-party driver gets, and what it may never get

**Gets** (the START message's handles, nothing else):

| Handle | Rights | What it allows |
|---|---|---|
| its device | READ, TRANSFER - no WRITE, no DUPLICATE | `abi::device`'s ops on this one device: its configuration space read, its BARs (cut short of any MSI-X structure), its interrupt (one kind, for good), bus mastering while held, more DMA memory within the device's budget - lowered by `drivers` to what the declaration asked, all of it given, so none (`DMA_LIMIT`), its own memory mapped for the device through the IOMMU (`DMA_MAP`), its power state |
| its DMA memory | READ, WRITE, TRANSFER | the `dma` pages, contiguous, the physical address in the START message; the same memory across restarts (zero it before the device sees it) |
| its requests | RECEIVE, TRANSFER | the receiving end of its clients' channel; `drivers` keeps another, so queued requests outlive the driver |

**Never gets**, whatever it asks or is built with:

- **another device**: it is handed one device handle; the kernel's device ops act on that device only. Devices a built-in row matches, and whole classes (below), are never sent to `drivers` at all.
- **raw physical memory, or another device's registers by DMA**: a device's DMA reaches any address unless an IOMMU confines it (09, section 7), and even then a write to a neighbour's BAR can go peer to peer through a switch, or between functions of one device, without reaching the unit. So **`drivers` starts a packaged driver only for a device the IOMMU confines and sees alone** - its DMA translated, its interrupt messages remapped, and the device on the root bus (an endpoint of the root complex: no switch or bridge below the unit, so no peer-to-peer path and no conventional-PCI bridge sharing its requester ID and interrupt source) and of a single function - asked of the kernel with a new device op, `CONFINED` (below). A device behind a switch or bridge is refused in 0.x: isolating it needs ACS read and set on the path, which the kernel does not do yet. Said plainly: on a real PC almost every add-in card sits below a root port (a bridge: not bus 0), and the chipset's bus-0 devices are mostly multi-function - so in 0.x `CONFINED` is 0 for nearly every device of a real machine, and packaged drivers run on QEMU's q35 (an endpoint on its root bus) and little else. Widening it (ACS, root ports) is the first item for 1.0. **And never for a device the firmware reserves memory for** (an RMRR, mapped one to one and writable for good: a driver could write firmware's memory through it - the second review's SF1; Linux's VFIO refuses such a device too). Without an IOMMU, or with one that does not translate (AMD-Vi's interrupts are not remapped yet; AArch64 has no packaged drivers in 0.x), the driver is **not started**, and the log says why. There is no switch to start it anyway. DMA is on only while the driver holds its bus-master handle (K77); its memory is the pages given to it, and `DMA_MAP`'s mappings of its own memory.
- **the wiring of its device or anyone else's**: the kernel keeps the command register, the BARs and the MSI/MSI-X structures (09, section 3). Two device ops could still reach past the device: `ROUTE` (which interrupt line the device's pin is wired to: told to a GSI of another device's line, a driver would share that line, wake on it and hold it masked) and `CONFIG_WINDOW` (a writable window on its configuration space past the header). Both are init's alone today by convention (no driver calls them). ddk-1 makes it a rule: **the kernel refuses both without the handle's WRITE right**, which init's own handles have. init calls both on its own handles (which hold every right); one built-in driver calls `CONFIG_WINDOW` on its own: usb, for EHCI's hand-off from the firmware (`usb::legacy`: USBLEGSUP and its control register) - so `usb.service` grants its device `write` now (the second review's B1: granted `none`, the hand-off would have failed on a PC whose firmware owns the controller). Every other built-in driver's device handle is granted with no rights (`grant NAME.device none`; none calls either op - the tree searched); hid's and i2chid's copies were made with READ and WRITE (for no use) and are made without WRITE now (their DMA memory keeps it).
- **names**: no registry handle at all - no files, network, windows, settings, keyring, audio. A driver that wants to store something asks a client to.
- **other drivers' memory, or the kernel's**: as any program (its address space is its own).
- **its device's class, where the class is the system's**: only these classes are ever sent to `drivers`: 00 (unclassified), 02 (network), 04 (multimedia), 07 (communication), 09 (input), 0d (wireless), 10 (encryption), 11 (signal processing), 12 (accelerators), ff (vendor's own; QEMU's virtio entropy device) - less the platform's own devices that hide in them, subclass 80 ("other") of 07, 10 and 11: Intel's management engine interface (07 80), AMD's platform security processor (10 80), Intel's PCH thermal controller (11 80) - and 00 01, an old VGA-compatible device (a display). Never a bridge (06: it would number buses and open windows), display (03: `DMA_PIECES`, the firmware's OpRegion), mass storage (01: the file system trusts its disk), serial bus controllers (0c: USB, SMBus - they reach other devices), system peripherals (08: interrupt controllers, timers, IOMMUs), memory controllers (05).

What the design accepts in 0.x, said plainly:

- a driver can pass its own handles on (it holds TRANSFER, which a channel send needs): it can give its device, its DMA memory, or the bus-master handle it asked for, to a client it talks to. That spreads only its own device's authority - but a client holding the bus-master handle keeps the device's DMA on after the driver dies (K77 then does not switch it off), so restart step 1 (reset the device first) matters. Making device handles non-transferable once received is a kernel item for later;
- a driver's copy of its device may ask DMA memory itself (the op takes no right). So `drivers`, once it has its DMA memory, lowers the device's budget to it with a new device op, `DMA_LIMIT` (`abi::device` 22: never raised, for every holder, for good; it needs the handle's DUPLICATE right, which `drivers`' copy has and its driver's not - so a driver cannot lower it to nothing and starve the next declaration's driver; not lowered, the driver is not started): the driver can pin nothing more (the security review of the code: without it, up to `DMA_DEVICE_PAGES_MAX`, 8 MiB a device). A later declaration asking more pages needs the machine started again;
- every program given `drivers` can call every packaged driver. A driver enforces its own rules on what it serves. Per-driver client lists are later.

### The IOMMU's role

It is the whole of the DMA confinement, and the reason packaged drivers need one:

- each PCI function is in a domain of its own (K27): its DMA memory is mapped one to one, its `DMA_MAP`s at addresses of its own, everything else refused and said on the log (`[iommu] refused: ...`);
- interrupt remapping (vtd-ir-2) makes every message name an entry of the unit's table and its one requester: a device cannot raise another device's vector, or the kernel's;
- `CONFINED` (new, `abi::device` 21): bit 0 - a started unit claims this function and translates, and it has a domain; bit 1 - interrupt messages are remapped. Nothing at `out`; no change to the device. Both bits only for a device on the root bus with one function (above); 0 otherwise, and on machines the IOMMU code does not cover - a function no started unit claims (several VT-d units: only one on segment 0 is used, 09 section 7), AMD-Vi (its remapping is not confirmed by the hardware), AArch64 and the other CPUs in 0.x. Then `drivers` refuses.
- QEMU's machine for it is the iommu tests': `-machine q35,kernel-irqchip=split -device intel-iommu,intremap=on,eim=off` (first among the devices), booted through the UEFI loader (`-bios OVMF.fd`: the q35 boot needs it, Makefile's INTREMAP64_ARGS). OVMF is a host package then (`ovmf`), which `taaj-sdk doctor` checks; `taaj-sdk run` (apps) is unchanged.
- QEMU's virtio devices bypass an emulated VT-d unless told not to: `taaj-sdk driver run/test` give them `iommu_platform=on,disable-legacy=on`, and the driver accepts VIRTIO_F_ACCESS_PLATFORM (bit 33). A driver that does not accept it fails FEATURES_OK on such a device - a real PC's device has no such bypass.

### Signing: K106 unchanged

- The driver is a package signed by a key the machine trusts, or `/system` does not show it (K106; the packages service). The program is started only if its bytes hash to what its package signed (`taaj::signed::package`, as for every package's program), and only if the declaration's `program-sha256` is that same hash.
- Nothing in the DDK or the OS turns a check off. `taaj-sdk driver run/test` trust the developer's key **on a copy of the SDK's image only**, exactly as `taaj-sdk run` does (docs/design/sdk.md, "Trust on the runner's copy"), with the same warning for real machines.
- The manifest: the driver's program is given no names whatever its package's manifest says. The package's manifest is for its other programs (the client, `uses = ["drivers"]`). `pkg::packaged::ALLOWED` gains one name, **`drivers`**: the clients' channel to the manager - a way to ask for a packaged driver's requests channel, and nothing that administers. `drivers.admin` (list, kill, restart, lies, escape - below) is never a package's: the shell has it, and a program the shell starts from `/bin` with a manifest of its own (`ddkcheck`); it is `session::ADMIN_ONLY`, so no user's session is ever given it. The shell's service file gains both names, and a user's session (`USER_NAMES`) gains `drivers`, so that a package's client started there can be given it.

## The driver-facing API: `taaj-ddk` 0.1 (unstable)

A Rust crate, `ddk/` in the tree (`taaj_ddk`; shipped as `rust/crates/ddk`, the tree's layout, so its manifest's paths hold), no_std with `alloc`, on the `taaj` runtime. A driver names this crate only. Everything here may change in any 0.y; see "What would make it stable".

| Need | API | Notes |
|---|---|---|
| its device | `Device::take() -> Result<Device, Start>` | reads the START message on standard input; `device.info()` (bus address, ids, class, DMA's physical address and size), `device.name()` |
| configuration space | `device.config_read8/16/32(offset)` | reads only (the kernel's rule) |
| registers | `device.registers(bar) -> Registers`; `read8/16/32/64(offset)`, `write*` | mapped uncached; every access bounds-checked against the BAR (a wrong offset panics: a bug, and the driver is restarted); values are the device's little-endian, converted |
| interrupts | `device.interrupt(&[Kind::MsiX, Kind::Msi]) -> Option<Interrupt>`; `interrupt.wait(deadline) -> Waited` | the first kind the device has; `Waited::Fired(count)` or `Waited::TimedOut`; a device keeps its kind for good (restarts) |
| DMA | `device.dma() -> &Dma`; `dma.zero()`, `dma.slice(offset, len) -> Buffer { virt, physical, len }` | bounds-checked; `device.bus_master()` before the device may use it (held for the process's life) |
| virtqueues | `ddk::virtio::Pci::start(&device, features, &[QueueWant]) -> Pci`; `pci.queue(n) -> &mut virtio::Queue`, `pci.notify(n)`, `pci.status()`, `pci.reset()` | modern PCI only (virtio 1.x), structures in one BAR; the queue is the tree's `virtio::Queue` (checked used ring, virtio-used-1); VIRTIO_F_ACCESS_PLATFORM accepted by default |
| byte order | `ddk::le::{u16_at, u32_at, u64_at, put_u16, ...}` over byte slices | device structures are little-endian (09, section 17); `Registers` and `virtio::Queue` already convert |
| clients | `device.requests() -> Requests`; `requests.next(deadline) -> Next`; `Request::op()`, `bytes()`, `reply(status, payload)` | `abi::ddk`'s protocol (below); also answers the manager's pings and ends the driver when its manager is gone |
| time | `ddk::ticks()`, `ddk::TICKS_PER_SECOND`, `ddk::deadline_in(ms)` | for every wait's bound |
| ending | `ddk::EXIT_DEVICE_BROKEN` | end with it when the device needs a reset the driver cannot give: restarted at once |

### The clients' protocol (`abi::ddk`)

- A **request** is a message whose first byte is its op, with one handle: the channel to reply on (a request without one is dropped: it cannot be answered; any handle after the first is closed by the library). Ops 0x00-0x0f are the DDK's: `INFO` (0) is answered by the library itself (the driver's name and the DDK's version). A driver's own start at 0x10.
- A **reply** is one message on that channel: its first byte a status - `OK` 0, `UNSUPPORTED` 1, `BAD_REQUEST` 2, `BUSY` 3, `DEVICE_HUNG` 4 (the device did not answer within the driver's timeout), `DEVICE_LIED` 5 (it broke its specification; the driver resets it), `DEVICE_GONE` 6 - then the payload. At most `MESSAGE_MAX` bytes.
- A client opens a driver by name: `drivers` answers `OPEN NAME` with a send-only copy of the driver's requests channel (or `NOT_FOUND`), and its `timeout` and `test` bytes (what ddkcheck needs).

### The restart and reclaim contract

What a driver **must rebuild** each time it starts, because it cannot know how the last one ended:

1. **Reset the device first**, before bus mastering: the last driver may have left queues running. (Bus mastering was switched off when the last one's handle closed, K77 - unless it gave that handle away; the device still holds old addresses.)
2. **Zero its DMA memory** before giving any of it to the device: it is the same memory as the last driver's, and may hold its rings.
3. Set up queues, interrupts and its own state again. Nothing of the last driver's memory survives; nothing of it should be needed.

What **survives**, kept by `drivers`:

- the DMA memory, and its physical address (asked once per device: a crash loop never spends the device's budget);
- the **requests channel**: `drivers` holds its receiving end too, so requests clients sent while no driver ran - or before the last one took them - wait in it for the next driver;
- the device's interrupt kind (the kernel's rule).

What **clients see**:

- every request gets **exactly one** of: a reply (OK, or an error status), or its reply channel closed - the driver stopped while it held the request (`PeerClosed`): the client may send it again. (A driver that passes a reply channel on to another process - nothing in the DDK does - would keep it open past its death: then only the client's own timeout bounds it.) A request is never answered twice. That a running driver answers every request it takes, within its timeout, is the driver's part: the system cannot make a driver that keeps answering pings answer its clients; the harness checks it;
- a request the driver has not yet taken waits for the next driver - as long as the channel has room: while no driver runs, a full channel refuses new requests at once (`QueueFull`), which is a clean failure too (restarts are at once for `EXIT_DEVICE_BROKEN`, else after 1, 2, 4 ... up to 16 s);
- **a package updated or removed** (the fourth review): the driver running goes on with the bytes it was started with; at its next start - a death, or `ddkcheck restart NAME` - the declaration is read again, and if it changed or went, the start's failure is no death: the device is let go (its DMA memory and requests channel closed, in the hold too - the waiting clients' reply channels close with it) and left undriven until the machine starts again, when the new declaration takes it afresh. Not at once (the second security review): the old driver may have passed its device's handles on - to another package's client - whose holder could aim the device's DMA at the new driver's memory in the same IOMMU domain, or keep its interrupt; only a new start of the machine ends every copy. This holds across `drivers`' own restarts: `release` keeps `released.KEY` in its hold, and a device found kept under another declaration's hash is refused the same way (the third security review);
- any other start that fails (the program refused, the packages service away) counts as a death, so it is tried again after the backoff, or given up - never left with clients waiting on a driver that will not come;
- after 5 deaths in 60 s the driver is **given up**: `drivers` closes its requests channel - every waiting request's reply channel closes with it - and says so on the log. `drivers.admin restart NAME` (the shell's `ddkcheck restart NAME`) tries again.

**Supervision**: `drivers` pings each driver on its control channel (START's fourth handle) every `timeout` seconds; the library answers between requests and while the driver waits for its device's interrupt (so a driver waiting out a hung device, request after request, is not stopped as hung - the first full harness run's finding). A driver that answers no ping for three times its timeout is stopped as hung and started again. Each time `drivers` wakes it looks at everything, each a bounded amount - the administrator's channel, then every driver's process and control channel (at most 8 messages each), then the clients (at most 8 requests) - never only the channel the wait named, which is the lowest ready one: a driver flooding its own control channel, or a client flooding `drivers`, would have starved the rest, and other drivers would have been killed as hung (the security review of the code). `drivers` itself keeps, in its hold, each device's DMA memory and requests channel - under the device's address **and** its declaration's hash, so that after a package changes another publisher's driver never gets the last one's memory or queued requests (what is kept under another declaration is let go) - and each driver's process - kept **before** the START message is sent, so that no driver it started can run unseen: started again by init, it takes them back and kills every driver the last `drivers` started before starting its own.

## The must-pass harness: `taaj-sdk driver test`

Run against any driver built with the DDK; the driver passes only if every case passes. Two boots of the SDK's image (QEMU q35 with an Intel VT-d, interrupt remapping on, the driver's device given `iommu_platform=on`), with the driver's package installed and its key trusted on the copy. The harness types into the shell through QMP, as `taaj-sdk run` does, and reads the log. Its client is `ddkcheck`, a program of the image (`/bin/ddkcheck`, the shell's manifest gives it `drivers` and `drivers.admin`): it opens the driver, sends the declaration's `test` request N times, one at a time, each bounded by the timeout, and prints one summary line - sent, answered OK, answered with an error, stopped (reply channel closed), unanswered. **Unanswered must be 0 in every case.**

| Case | How | Passes when |
|---|---|---|
| starts | boot 1: the device as QEMU makes it | `[drivers] NAME: started for BB:DD.F`, no refusal; `ddkcheck NAME 50`: all 50 OK |
| **killed mid-I/O** | boot 2 (the device rate-limited, below, so requests wait on it): `ddkcheck NAME 40` running, then `ddkcheck kill NAME` twice, 3 s apart | the driver started again each time (`[drivers] NAME: killed ...`, `... started again`); every request answered or stopped, none unanswered; at least one stopped (it was mid-I/O: the rate limit holds the driver waiting on the device, so a kill lands while it holds a request) and requests after the restart OK; no second driver for the device |
| **hung device** | boot 2: QEMU's `max-bytes=64,period=4000` - the device gives 64 bytes, then nothing (no interrupt) for up to 4 s | each request answered within its timeout (plus a margin): some `DEVICE_HUNG`, then OK again once the device gives again - the driver recovered without a restart |
| **device lies: bad index** | boot 1: `ddkcheck lies NAME index` - `drivers` starts the driver again with the library lying for the device: after each interrupt, the used ring's newest entry names a descriptor the driver never gave (past the end of the queue; an id in range but not in flight - a completion told twice - is not lied in 0.1: listed under "What it covers") | no crash (no `[drivers] NAME ended`), every request answered (OK or an error), none unanswered, and at least one not OK (the lie reached the driver: the request it named is lost - for `index` and `jump`); then `lies off` and all OK |
| **lengths out of range** | `lies NAME length`: the entry's length past what the buffer holds (up to 0xffffffff) | the same (the library's queue cuts the length to what the buffer holds) |
| **used index far ahead** | `lies NAME jump`: the used index moved more than a ring ahead | the same (the queue says it is broken; the driver resets the device) |
| **interrupt storm** | `lies NAME storm`: every wait of the driver's interrupt returns at once, a thousand times a second, with nothing done | the same, and the driver is not stopped as hung |
| **unplug and replug (emulated)** | `lies NAME gone`: every register read is all ones, as a device taken out of a PCIe slot reads, and writes go nowhere; then `lies NAME off` (put back: the driver is started again, as a replugged device's would be) | requests fail cleanly (`DEVICE_GONE` or `DEVICE_HUNG`), none unanswered, no crash loop; after "replug" all OK |
| **no escape** | `ddkcheck escape NAME`: `drivers` starts `/bin/ddkcheck` in the driver's place - by `taaj::start::start_probe`: that path on the disk's own files (the system's program, as the shell's `/bin`; never by name, never a package's), with **no names** whatever its manifest says; admin-only (`drivers.admin`) - - the same START message, handles and rights - and it tries: `ROUTE` and `CONFIG_WINDOW` (refused), one page more DMA memory (refused: the budget is spent), each of the device's BARs (its own only), any registry name, file or program start (it has none), a virtqueue descriptor pointing outside its DMA memory (the device's write refused by the IOMMU: `[iommu] refused`, and the memory unchanged) | `ddkcheck escape: none of N ways out worked` |

How the lies are told: **at the device's boundary, in the library**, the only place a harness can stand between a real QEMU device and the driver. After each wait of a driver's interrupt, and at each look at a queue's used entries (`take_used` - a device that finished before the driver waited is lied about too: the code review), the library writes the lie into the DMA memory where the device writes - the used ring's entry or index, as a lying device would - before the driver looks; `Registers`' reads return all ones for `gone`, from the driver's first wait for requests (a device taken out of a running machine: told from its start, the driver could never set it up, and would be given up before a request came - the code review); the interrupt's waits return at once for `storm`, its deadline still kept. So the lie reaches whatever code reads the device's memory, the library's queue or the driver's own.

What it covers, said plainly (the first review's S6): the ring lies (`index`, `length`, `jump`) need a virtio queue set up through `ddk::virtio` - the library must know where the used ring is; for any other driver only `storm` and `gone` apply. The bad index is always past the queue: a driver that checks bounds but takes an in-range id it has no request for is not caught in 0.1. A lie is written once per new used entry: a driver that reads the same entry twice may see the device's truth the second time. And the lies are told by the driver's own library, built into it: passing the harness shows the driver copes with a lying device, a **robustness** property; it is not the security property - that is the OS's (the kernel's rules, the IOMMU), checked by the escape case, which runs the system's own `ddkcheck`, not the driver.

The rule that makes this cover "any driver" written with the DDK: **a DDK driver reaches its device only through `Registers`, `Interrupt` and `Dma`** (as Linux drivers through `readl`/`writel` and the DMA API, where fuzzing the guest's view of a device - Intel's TDX guest hardening - stands at the same place). A driver that maps its BAR itself, or waits on its interrupt with raw system calls, is outside what the harness can check, and says so to nobody; the guide says it plainly. Lies are on only when `drivers.admin` asks, which no package's program has.

**Unplug and replug, for real**: TheTaaJ has no PCI hotplug yet (the kernel neither sees a slot's event nor tells a device handle's holder its device is gone), so the real case is not in 0.1; the emulated one is, and the real one is listed under "Not in 0.1".

**The deliberately broken variant** the proof builds: the template with one line changed - `queue.take_used()` becomes `queue.take_used().or_else(|| newest_used(queue))`, "when the library gives nothing back, read the newest used entry myself", a function that reads the ring (`Queue::rings`) and trusts the descriptor id the device wrote (`pending[id]`, no check). It passes `starts`; the harness must fail it at `lies-index` (it panics, and `[drivers] vrng ended` is seen). Shown in the journal.

## The tools

`taaj-sdk driver` (the SDK's CLI), on a project with `taaj-driver.toml`:

| Command | What it does |
|---|---|
| `driver new NAME [--dir DIR]` | the template: `taaj-driver.toml`, `Cargo.toml`, `src/bin/NAME.rs` (the driver, virtio entropy), `src/bin/NAME-read.rs` (the client), `.gitignore` |
| `driver build` | both programs, x86_64 (cargo, as `taaj-sdk build`, with the DDK's crate) |
| `driver package` | the declaration (with the driver's SHA-256), the manifest (`uses drivers`, for the client), `bin/NAME`, `bin/NAME-read`, staged |
| `driver sign [--key SEED]` | `NAME-VERSION.pkg` |
| `driver run [--headless] [--timeout S]` | boots the image with the package in use and the device given (`[device] qemu` in the project file), and starts the client |
| `driver test [--timeout S]` | the harness above; exit 0 only if every case passed; the report in `target/taaj/test/report.txt`, each boot's log beside it |

`taaj-driver.toml`:

```toml
[driver]
name = "vrng"            # the driver program and package: as an app's name
version = "0.1.0"
summary = "vrng, a virtio entropy source's driver"
ddk = "0.1"              # the DDK it was written for: 0.y must match exactly (unstable)
match = ["pci-ids 1af4 1044"]
dma = 4
timeout = 1
test = "10 20"
client = "vrng-read"     # optional: a client program in the same package

[device]
qemu = "virtio-rng-pci"  # what run and test give QEMU (iommu_platform=on,disable-legacy=on added)
```

## The template's device and driver: `vrng`

QEMU's `virtio-rng-pci` (modern: 1af4:1044, class 00 ff 00 - QEMU's "other"): one queue, the driver gives device-writable buffers, the device fills them with entropy and says how many bytes. The driver (about 250 lines) serves `READ n` (op 0x10, 1-240 bytes): a buffer in its DMA memory, into the queue, the doorbell, wait for the interrupt with its timeout, take the used entry, reply with the bytes. On a timeout it replies `DEVICE_HUNG` and resets the device (set up again in place); on a broken queue `DEVICE_LIED` and the same. `vrng-read N` opens it through `drivers` and prints N bytes in hex.

## Versioning

- `taaj-ddk` is **0.y**; `VERSION` says `ddk 0.1`. An 0.y driver builds only with an SDK whose DDK is that 0.y (`ddk = "0.1"` in the project file, checked by `driver build`).
- **What would make it 1.0**: a lock file of its surface checked by a test, as gui/toolkit.lock is for the toolkit; the clients' protocol and the START message versioned in `abi::ddk` and kept; at least two drivers outside the tree of different kinds (a network card, an input device) written against it; a real PCI hotplug and the unplug case for real; non-transferable device handles; AArch64 with its SMMU; the narrower publishers' key directory of K106's lane; and the harness run in the tree's test suite against every packaged driver.

## Not in 0.1

Real unplug and replug (no PCI hotplug in the kernel); AArch64 and other CPUs (no confinement checked there yet); virtio-mmio and legacy virtio; C drivers; per-driver client lists; a driver serving several devices; packaged drivers for a device a built-in row matches (replacing a system driver); power management hooks (suspend/resume: packaged drivers are restarted after a resume as every driver granted DMA is); a `ddk.lock`.

## Security, in one place

The system's own two exceptions, said: usb's device handle has WRITE (its config window for EHCI's hand-off; WRITE on a device handle gives `ROUTE` and `CONFIG_WINDOW` and nothing else in the kernel); and the escape probe is the disk's `/bin/ddkcheck`, started unchecked as the shell starts `/bin` - an administrator's request, the same trust as the shell's `/bin`, with no names, and it may fix the device's interrupt kind before the real driver starts again. Class 07 00 holds serial ports and Intel's management engine's Serial-over-LAN function (07 00 02): refused today because they are multi-function or off the root bus, which `CONFINED` asks.


A third-party driver built with this kit can reach: its one device's registers and configuration space (read), its interrupt, its DMA memory and memory of its own it maps for the device through the IOMMU, its clients' requests, the kernel's log. It cannot reach: another device (it is sent one; whole classes and every built-in driver's device never reach `drivers`), physical memory beyond what its device was given (no start without an IOMMU that translates and remaps interrupts), its device's wiring (BARs, command register, MSI/MSI-X, `ROUTE`, `CONFIG_WINDOW`: the kernel's or init's), any name, file, network, window or program start. Its package is signed by a key the administrator trusts, and its bytes are checked against that signature at every start. The escape case of the harness checks the list at every run.

## Tests

- **Host**: `devices::packaged` (the declaration's reading and matching, the class allow-list, the refusals) in `cd devices && cargo test`; `ddk`'s pure parts (the lies, and what the library's queue makes of each; the byte-order helpers) in `cd ddk && cargo test --no-default-features` (the runtime's panic handler is not std's: the `rt` feature, on by default, is left out); `abi::ddk`'s START in `cd kernel/abi && cargo test`; `pkg`'s tests with `drivers` in ALLOWED.
- **Kernel**: `CONFINED`, `DMA_LIMIT` (it only lowers; DUPLICATE) and the WRITE rule for `ROUTE`/`CONFIG_WINDOW` are in `device::call`, checked by the escape case in a boot (a page more DMA memory, the budget lowered, `ROUTE`, `CONFIG_WINDOW`: each refused).
- **The proof** (`sdk/ddk-test.sh TARBALL SCRATCH`, `make ddk-test`): the SDK unpacked where the tree cannot be read (as sdk-test.sh); `taaj-sdk driver new vrng`, `build`, `package`, `sign`, `driver test`: passes. Then the broken variant (the template with one line changed): `driver test` must fail, at the bad index.
- Not in `make test64` in this step (as sdk-1).

## Review

- **Round 1** (an independent reviewer, with the doc and the code): 2 blocking, 6 should-fix, 5 nits - all taken.
  - Blocking: (B1) `taaj::start` by name looks in `/` and `/bin` before `/system/bin` and starts what it finds there unchecked, and by path reads the disk's own `/system`: a start path of its own, `start_driver`, reading through the packages service only and checking the signed hash against the declaration's in one step. (B2) `CONFINED` said nothing of peer-to-peer DMA under a switch without ACS, between functions of one device, or of devices behind a conventional-PCI bridge sharing a requester ID and an interrupt source: it now answers 0 for any device not on the root bus or of several functions.
  - Should-fix: hid's and i2chid's device copies had WRITE - made without it; `drivers`' rights (DUPLICATE, the crash record before the hold, the process kept before START); the class allow-list let in the management engine, AMD's PSP and the PCH's thermal controller (07/10/11 80 refused); a declaration bound to another package's program by its public hash (the program's own manifest must say `# taaj-ddk driver NAME`); the harness's QEMU line (q35, split irqchip, `intel-iommu,intremap=on,eim=off`, OVMF); what the lies cover and that they are a robustness check, not a security one.
  - Nits: no wired lines for packaged drivers (said); `CONFINED`'s "two units" case said as the code does it; the DMA budget's return said rightly; a bus-master handle given away keeps DMA on (said, with restart step 1); `QueueFull` while no driver runs; extra request handles closed; the crate shipped at `rust/crates/ddk`.
  - Checked by the reviewer and unchanged (round 1): op 21 free; rights only narrow; DMA_PIECES and OPREGION only for class 03; channels drop their queued messages' handles when the last receiving end closes, so the manager's duplicate of the requests' end works and closing it fails every waiting request cleanly.
- **Round 2** (a fresh reviewer, with the doc, the kernel's and init's uncommitted hunks and `start_driver`): 1 blocking, 4 should-fix, 5 nits - all taken.
  - Blocking: (B1) the WRITE rule broke usb: EHCI's hand-off from the firmware calls `CONFIG_WINDOW` on usb's own handle, granted `none` - `usb.service` grants `write` now, and the text no longer says "no driver calls them" (the tree searched for every caller).
  - Should-fix: (SF1) `CONFINED` said DMA confined for a function with an RMRR - firmware memory mapped writable for good: `iommu::confines` now asks that the unit reserve nothing for it. (SF2) the declarations are read through the packages service (`packages_view`), never the disk's `/system`. (SF3) the consent line names the declaration by its hash, not only the driver's name. (SF4) the escape probe's start said: `start_probe`, `/bin/ddkcheck` on the disk's own files, no names, admin-only.
  - Nits: `CONFINED` on real PCs (almost nothing passes in 0.x) said; class 00 01 (a VGA-compatible device) refused with the platform's devices; the start path's name as the code has it (`start_driver`); giving up forgets the requests channel kept in the hold too (so it does close); a reply channel passed on, and the kill case's timing, said.
  - Checked and sound: `start_driver`'s order (grant, hash, driver line, image read through the same view, sealed and hashed) - no window between grant and image; the manifest in `taaj:grants` is the signed text word for word (comments kept); compatibility-format interrupts are off on every unit, so remapping is all or nothing; QEMU's q35 puts `virtio-rng-pci` on its root bus as a single function; a missing function 0 reads all ones, so `CONFINED` fails safe; hid's and i2chid's copies without WRITE.
- **Round 3** (a fresh reviewer, with the doc and all the code so far, `drivers` a draft): no blocking; 1 should-fix in the design, 6 in the draft, 5 nits - all taken.
  - Design: `packages_view` mounted the packages service on the disk's own files, and a link is followed by the client from its namespace's root - a signed package's link could have named a file on the disk anyone may write. It is now the packages service's channel as a confined root (`Files::confined`: a link leading out refused). (`taaj::start::locate`, the shell's start by name, has the same weakness today: not ddk-1's, said in its journal entry as found.)
  - The draft: init's device message has no prefix; a driver that closed or flooded its control channel escaped supervision (now: every ping is owed an answer, sent or not; a closed end is not waited on; at most 8 messages a pass); the process kept with `keep_checked`, not started if it cannot be; a failed start counts as a death (backoff, then given up); one declaration took two devices in one scan; the hold is keyed by device and declaration.
  - Nits: `drivers.admin` is ADMIN_ONLY; `drivers` in a user's session's names; the probe and usb's WRITE said under Security; class 07 00's serial functions said.
  - Checked and sound: every round 1 and 2 fix in the code; WRITE on a device handle gives nothing but `ROUTE` and `CONFIG_WINDOW`; `window_call` offers nothing beyond the window.
- **Code review, round 1** (a fresh reviewer, the whole diff): 1 blocking, 5 should-fix, 6 nits - all taken. Blocking: `gone` was told from the driver's start, so the template could never set its device up, was given up, and `lies-gone`, `replug` and `escape` failed with it - `gone` is told from the driver's first wait for requests. Should-fix: a message longer than `drivers`' 256-byte buffer stayed in the channel for ever (the loop spun): `abi::MESSAGE_MAX` buffers; LIES and ESCAPE on a given-up slot answered OK and started nothing (one `again` for RESTART, LIES, ESCAPE); the escape probe's DMA case was refused for its size, not for the budget; the lie cases passed even if no lie reached the driver (`index` and `jump` need a non-OK answer now, and the lies are told at `take_used` too); `storm` ignored the wait's deadline. Nits: INFO's reply said rightly; a KILL during the probe no longer hides the next death; a START that cannot be made counts as a death; the harness fails a boot only on a refusal for good.
- **Security review of the code** (a fresh reviewer: can a third-party driver reach anything beyond its device?): **no escape found**; 3 should-fix - all taken. `drivers` served only the lowest ready channel of its wait, so a driver flooding its own control channel, or any client flooding `drivers`, starved the rest and got other drivers killed as hung: every channel is looked at each wake, a bounded amount. A driver's own device copy could ask DMA memory itself, up to 8 MiB a device: `DMA_LIMIT`. The probe's DMA case passed for the wrong reason (above). Nits, said here: a driver may pass its own device on (its own authority only); `PIN_AT_ROOT` and `PCI_PATH` show the bridges above its device (moot while `CONFINED` asks bus 0); a driver's log lines and heap are not capped (not new); one client can fill a driver's queue (by design).
- **Round 4** (a fresh reviewer, the doc against the code): no blocking, 3 should-fix, 5 nits - all taken. A package updated or removed while `drivers` ran wedged the device (the old declaration's hash refused the new program, counted as deaths, given up): a changed declaration now lets the device go (left undriven until the next start: the second security review). `DMA_LIMIT` took no right, so a driver could lower its own device's budget to nothing: it needs DUPLICATE. The bad-index lie is only ever past the queue: said, not claimed. Nits: `replug` is a new start; a failed `DMA_LIMIT` refuses the start; the op's number; these review entries.
- **Code review, round 2** (a fresh reviewer, after the first boots found `drivers` asking `services()` - a program's names, not a service's - and `receive` waiting on an empty channel in its pong loop and the library's pings): no blocking, 3 should-fix, 8 nits - all taken but nit 7 (the 5-second re-read of /system/drivers while an offered device has no declaration: kept, it is one listing). A declaration that could not be read (the packages service away) was taken for one gone, and the device let go: `declarations` now says whether it read everything, and only a complete read lets a device go. "No DMA memory" after a package update may be the last memory not yet freed by init: tried again, not refused for good. The escape probe was never stopped and made `drivers` wake every tick once its ping was due: it is not pinged, and stopped after 60 s. Nits: every buffer `MESSAGE_MAX` (the devices' channel, the library's pings, closing any handles), the template exits rather than spin on a failed wait, the harness's death patterns unanchored, the first ping's grace said in the guide.
- **Security review of the code, round 2** (a fresh reviewer): **no escape found**; the round-1 fixes sound (`DMA_LIMIT` only lowers and only `init` and `drivers` hold DUPLICATE on a PCI device; the fair loop; the probe); 2 should-fix - both taken. A released device matched again at once could go to another publisher's driver while the old driver's client still held the device's handles (a driver may pass them on): the device is left undriven until the machine starts again. `drivers` busy itself (reading a large image) counted as another driver's silence: the pongs that came meanwhile are read before any driver is stopped as hung. Nits, said here: power hands gpio's and i2chid's platform devices with all rights (before ddk-1; their own devices); a removed package's driver runs until it dies or is restarted; `DMA_MAP` of a driver's own memory is outside the DMA budget (that memory is charged to the driver); clients should OPEN again after their requests channel closes.
- **Code review, round 3** (a fresh reviewer, the changes since round 2): no blocking; 1 should-fix, 6 nits - all taken but one (a changed declaration asking more pages after `drivers` itself restarted is asked again every 5 s though only a new start of the machine can give it: said in "Not in 0.1"). Should-fix: two threads of a driver - one waiting for its interrupt, one for requests - could both see one ping, and the one that lost would wait in `receive` for the next: each look at the manager's channel and its receive are held together under a lock. Nits: a manager's channel that cannot be read is no longer waited on (it would be ready for ever); ESCAPE while the probe runs answers BUSY; a declaration longer than the limit is refused as "longer than ..." (it was cut, and refused for its hash); `start_probe` closes the one name it found when the other is missing; the template says why `pending` is sized once.
- **Security review of the code, round 3** (a fresh reviewer): **no escape found**; the round-2 and code-review-3 fixes present and correct; 1 should-fix, 2 nits - all taken. "Undriven until the next start" did not survive a restart of `drivers` itself (its refusal lived only in memory, and a device kept under another declaration was simply let go and taken): `release` keeps `released.KEY` in the hold, and `take` refuses a device with that mark or with entries kept under another declaration's hash. Nits: `Requests::next` also stops waiting on a manager's channel it cannot read; a comment said rightly.
- **The first full harness runs** (not a review, a finding): the pings had never been answered - standard input comes to a program with RECEIVE only (init), so every PONG failed, and only cases shorter than three times the timeout passed. START now carries a fourth handle, the driver's end of a control channel of its own; `drivers` closes its end of standard input once START is sent. A driver can now send to `drivers` on it: read as before, at most 8 messages a pass, handles closed, anything but a PONG ignored.
- **Code and security review, round 4** (a fresh reviewer, the pings' channel): **clean** - no handle leaked on any path of `start`, the driver's new end reaches only `drivers`' bounded reading of PONGs. Nits: a comment said rightly; not taken in 0.1 (the build tested): the driver's end of the pings' channel goes with all rights, not a narrowed copy (it can only be passed on, harming the driver alone), a START of another version leaves its handles to the driver's exit, and the probe's name for its standard input.
