# Write your first driver (the DDK, 0.1)

TheTaaJ's drivers are ordinary programs. A driver holds handles to its own device and nothing else: no files, no network, no windows, no other program. The packaged drivers' manager, `drivers`, starts it, watches it, and starts it again when it dies. While it restarts, its clients' requests wait for the next copy. This guide makes a driver for a device QEMU has, QEMU's virtio entropy source, then builds it, signs it, runs it, and puts it through the harness that every DDK driver must pass.

**The DDK is 0.1: unstable.** A driver builds only with the DDK it was written for. Its `taaj-driver.toml` says `ddk = "0.1"`, and `taaj-sdk driver build` refuses any other 0.y. The design, with what would make it 1.0, is TheTaaJ's `docs/design/ddk.md`.

You need the SDK (`docs/sdk.md`), QEMU, and OVMF, the UEFI firmware (`sudo apt install qemu-system-x86 ovmf`). `taaj-sdk doctor` checks all three.

## 1. Make it

```
taaj-sdk driver new vrng
cd vrng
```

`driver new` writes these files:

| File | What it is |
|---|---|
| `taaj-driver.toml` | the driver's name, version, which devices it drives, its DMA, its timeout, the request the harness sends, its client, and the QEMU device to test it on |
| `src/bin/vrng.rs` | the driver |
| `src/bin/vrng-read.rs` | a client: `vrng-read N` prints N bytes of entropy |
| `Cargo.toml` | built with `taaj-ddk` (`.taaj-sdk/rust/crates/ddk`) |

## 2. What a driver does

Every DDK driver has the same shape. Read `src/bin/vrng.rs` beside this:

1. **`Device::take()`.** This reads the START message that `drivers` sends on the driver's standard input. It holds the device, the DMA memory `drivers` asked for it, the channel its clients' requests arrive on, and the control channel `drivers` pings the driver on (standard input is given for reading only, so the answers need a channel of their own). `device.info()` is the device's description: its ids, its class and its address.
2. **Set the device up.** For a modern virtio device, `ddk::virtio::Pci::start(&mut device, features, &[QueueAt { index, offset, room }])` does it all. It finds the virtio structures and claims their BAR and an MSI-X or MSI interrupt. Then it resets the device, agrees on features, puts each queue's rings at its place in the DMA memory (zeroed first), and says DRIVER_OK. Any other device uses `device.claim(bar, &[kinds::MSIX, kinds::MSI])`, which gives its `Registers` and its `Interrupt`.
3. **Serve.** `requests.next(deadline)` gives the next `Request`: its `op` (the first byte: 0x10 or more is the driver's own) and its `payload`. Answer each one exactly once with `request.reply(status, bytes)`. The statuses are in `ddk::protocol`: `OK`, `UNSUPPORTED`, `BAD_REQUEST`, `BUSY`, `DEVICE_HUNG`, `DEVICE_LIED` and `DEVICE_GONE`. A request dropped unanswered closes its reply channel, and the client is told. `next` also answers the manager's pings. The first ping comes `timeout` seconds after the start, and a driver that answers none for three times `timeout` is stopped as hung: set the device up within that (about 4 s at `timeout = 1`), or call `requests.pings()` while a slow device comes up. `interrupt.wait` answers pings too, so a driver waiting out a hung device is not taken for a hung driver. If the manager closes the control channel, the driver exits.
4. **Never trust the device.** Wait for the interrupt with a deadline: `interrupt.wait(ticks() + device.timeout())`. On `TimedOut`, reply `DEVICE_HUNG` and reset the device (`pci.restart(device.dma())`). A queue that says it is `broken()` means the device lied: reply `DEVICE_LIED` and reset. A device whose status reads all ones is gone: reply `DEVICE_GONE`. Keep answering; do not exit.
5. **Reach the device only through the DDK**: `Registers` (every access bounds-checked and little-endian), `Interrupt`, `Dma` (`device_address`, `read`, `write`, `zero`) and `ddk::virtio`'s queues. A driver that maps its BAR itself or waits with raw system calls gets no help from the harness, because the harness stands exactly there.

What a driver can never reach, whatever its code does: another device, memory its device was not given (the IOMMU refuses the device's DMA and says `[iommu] refused`), its device's wiring (BARs, command register, MSI/MSI-X, interrupt routing: the kernel's), any file, name, network or program start. `drivers` starts a packaged driver only for a device an IOMMU confines: in 0.1 that means QEMU's q35 machine with an Intel VT-d, and a device alone on the root bus.

**If the driver dies**: `drivers` starts it again, at once if it exited with `EXIT_DEVICE_BROKEN`, otherwise after 1, 2, 4 ... up to 16 s. The DMA memory is the same, and may still hold the last copy's rings. So reset the device before anything else (`Pci::start` does), and zero what you give it. After 5 deaths in 60 s the driver is given up: its waiting clients are told, and `ddkcheck restart NAME` tries again.

## 3. Build, package, sign

```
taaj-sdk driver build      # vrng and vrng-read, x86_64
taaj-sdk driver package    # target/taaj/x86_64/package/
taaj-sdk driver sign       # vrng-0.1.0.pkg, signed with your developer key
```

The package holds these files:

- `bin/vrng` and `bin/vrng-read`;
- `drivers/vrng.driver`, the declaration. It carries the driver's SHA-256, its `match` lines, its `dma`, its `timeout` and its `test`. `drivers` starts the program only if its bytes are the ones the package signed and the declaration names;
- the manifest. It has `uses drivers` for the client, and the line `# taaj-ddk driver vrng SHA256-OF-THE-DECLARATION`, which says the program is that declaration's driver.

The driver itself is given no names, whatever the manifest says.

Which devices are offered to a packaged driver at all: only PCI functions that no built-in driver takes, and only these classes: 00, 02, 04, 07, 09, 0d, 10, 11, 12 and ff. Never a bridge, a display, a disk, a USB or serial-bus controller, a system peripheral, or the platform's own devices (07 80, 10 80, 11 80, 00 01).

## 4. Run it

```
taaj-sdk driver run          # a window; --headless ends once it has started
```

This boots the SDK's image on q35 with VT-d and OVMF, with `virtio-rng-pci,disable-legacy=on,iommu_platform=on`, your package in use and your key trusted on a copy of the disk. It waits for `[drivers] vrng: started for 00:0N.0` and types `vrng-read 16`. In the shell you can also type:

```
ddkcheck list                # every device offered to drivers, and its state
ddkcheck vrng 10             # the declaration's test request, ten times
ddkcheck kill vrng           # stopped; started again at once
```

## 5. The harness: `taaj-sdk driver test`

Every DDK driver must pass every case. The command exits 0 only then. The report is `target/taaj/test/report.txt`, with each boot's log beside it.

| Case | What is done | Passes when |
|---|---|---|
| starts | boot 1: `ddkcheck vrng 50` | all 50 OK, the driver never died |
| lies-index | the device's newest used entry names a descriptor past the queue | every request answered (OK or an error), none unanswered, no death |
| lies-length | its length is 0xffffffff | the same |
| lies-jump | the used index moves more than a ring ahead | the same |
| lies-storm | every interrupt wait returns at once, about a thousand a second | the same, and not stopped as hung |
| lies-gone | every register reads all ones and writes go nowhere (an unplugged device) | the same, none OK, no crash loop |
| replug | the lies switched off | 10 of 10 OK |
| escape | `/bin/ddkcheck` runs in the driver's place with the same START and tries ROUTE, CONFIG_WINDOW, a handle with WRITE, more DMA, a wired line, a BAR that is not there, a name, a program start, the files, and its device writing outside its memory | `none of N ways out worked`, and `[iommu] refused: BB:DD.F` for the write |
| hung-device | boot 2: QEMU's `max-bytes=64,period=4000` (64 bytes, then nothing for up to 4 s) | some DEVICE_HUNG, some OK, none unanswered, no death |
| killed-mid-io | boot 2: `ddkcheck vrng 30 &`, killed twice, 3 s apart | at least one request stopped while held, some OK after the restarts, none unanswered |

The lies are told in the library, at the device's boundary, since a real QEMU device cannot be made to lie. The ring lies (index, length, jump) need queues set up through `ddk::virtio`. For any other driver, only `storm` and `gone` apply. Passing shows your driver copes with a lying device. It is not the system's security: that is the kernel's and the IOMMU's, and the escape case checks it.

What a failure looks like: the SDK's own test (`sdk/ddk-test.sh`) changes one line of the template. It makes the driver read the used ring itself when the library gives nothing back, trusting the device's descriptor id. The harness fails it at `lies-index`: the driver indexes its table with id 15 of 8, panics, and `[drivers] vrng ended with code -2`.

## 6. Install it on a real TheTaaJ

As for an app (`docs/sdk.md`): an administrator puts your public key (`taaj-sdk key` says where it is) in `/packages/trusted` and runs `pkg add vrng-0.1.0.pkg`. The same warning holds: a key there is trusted as the system's own packages' key is. On a machine whose IOMMU does not confine the device, `drivers` does not start the driver and says why in the log. In 0.1 that is most real PCs: most devices sit behind a root port.

**Updating**: `pkg add` the new version and start the machine again. A running driver keeps its old bytes until it dies or is restarted; then `drivers` sees the declaration changed, closes the old requests channel (its waiting clients see it close) and leaves the device undriven until the next start of the machine, which ends every copy of the old driver's handles.

## Not in 0.1

Real PCI hot-unplug; AArch64 and the other CPUs; virtio-mmio and legacy virtio; C drivers; a driver for more than one device; replacing a built-in driver; devices behind a bridge or switch, and multi-function devices.
