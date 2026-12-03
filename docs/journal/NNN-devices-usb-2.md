# USB as a bus, and USB 3 hubs (K78, K2)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-03. The user's list of 2026-12-03: the fifth branch, after `devices-irq-dma`, on which it is stacked.*

## Why

- **K78, USB as a bus.** One program, `usb`, did everything on the xHCI controller: it enumerated the devices, turned the keyboard's reports into keys, the mouse's into pointer moves, and spoke SCSI to the stick. A bug in any of it - or a stick that stopped answering - cost all of it. `usb64-test` showed it on purpose: `disk stall` made `usb` silent, init restarted it, and the restarted program reset the controller, so every device on it went away and came back - the keyboard with the stick. And only one stick could be driven: the controller's DMA memory had one buffer for one disk.
- **K2's rest, USB 3 hubs.** Hubs were driven since entry 260 - USB 2 ones, as QEMU's is. A USB 3 hub is a different device on the SuperSpeed root ports: its own descriptor, its own port bits, and it must be told its depth before its ports work. A real PC's USB 3 hub (or a monitor's, a dock's) was left undriven.

## What changed

### K78: the bus driver and two class drivers

Three programs where there was one, each a service of init's:

- **`usb`**, the bus driver: the controller, enumeration, hubs (and their status-change reports), and nothing of any class. It hands each device to its class driver on a channel, and passes on what the device's interrupt endpoints say.
- **`usbhid`**: boot keyboards and mice. What `usb` did with their reports before - the same decoder, the same key repeat, the same pointer reports - moved here unchanged.
- **`usbstorage`**: sticks. SCSI over the Bulk-Only Transport, as `usb::storage` has done since entry 112 - now through a `Transport` (below). It serves the disk's requests when a stick is the disk, and is the disk's driver for init (watched with `block-info`, finished after fs).

What they say to each other is `usb::class` (new, in the `usb` crate, with host tests):

- `Hello { nonce }` from a class driver that has (re)started; `usb` answers `Welcome { nonce }`, then `Attached` for each device of that class. The class driver drops everything before its own `Welcome`: what was meant for its last life. `usb` also sends `Welcome { 0 }` when it starts itself, so a class driver that outlived the bus drops what it had.
- `Attached` / `Detached`: a device came or went - its slot, where it is, its ids, and for a keyboard or mouse its endpoint, for a stick its interface and bulk pipes.
- `Report`: a keyboard's or mouse's report, to `usbhid`. `usb` asks for the next one itself.
- `Bulk`, `ClearStall`, `Reset` from `usbstorage`, each answered `Done`. **`usb` checks every request** against what it handed out (`class::bulk_allowed`): a slot that is one of `usbstorage`'s sticks, one of that stick's two bulk endpoints, inside its buffer. The class driver never names a control request: the two the class needs (CLEAR_FEATURE on a bulk endpoint, the Bulk-Only reset) are asked for by name and built by `usb`. Anything else is refused and logged ("[usb] usbstorage asked for ... - refused").

The sticks' data goes through a buffer of their own: 33 pages of the controller's DMA memory (`devices::USB_STICK_BUFFER_PAGES`), allocated by init (kept with keeper, as the controller's memory is, so a restarted `usb` is given the same and the device's DMA budget is not spent again on every restart), given to `usb` with the controller's description, and handed by `usb` to `usbstorage` with `Welcome`. `usbstorage` maps it; the controller moves the bytes straight into it (`Controller::bulk_at`, a bulk transfer at a physical address that is not the controller's own memory). So the stick's driver reaches its data and nothing of the controller's rings and contexts. The controller's own DMA memory shrank by the 33 pages its one stick buffer took (102 to 69 pages).

`usb::storage` was made to work over any `Transport` (bulk transfers, clearing a stall, the reset, the buffer): `OnController` is one in the controller's own program - the simulator's tests use it - and `usbstorage`'s asks `usb`. `device::attach` no longer starts a stick: it configures it and gives its `Pipes`; `Storage::start` runs in the class driver. Every stick is configured, not only the first: `usbstorage` starts each, names it and gives its size; the first is the disk, the others say "- another stick, not the disk".

init: the two channels (`usb.hid.link`, `usb.storage.link`, both ends kept by init so either side restarted finds the same channel), pings for each class driver, `usbhid.service` and `usbstorage.service`, the disk's driver is `usbstorage` when a stick is the disk, and `init.conf` starts them (`usbstorage` early with `usb` when a stick is the disk).

### K2: USB 3 hubs

`device::set_up_hub` asks a SuperSpeed hub for its own descriptor (0x2A) and sends SET_HUB_DEPTH (its tiers below the root port) before its ports are powered; `hub_port_change` clears USB 3's change bits (connection, over-current, reset, warm reset, link state, configuration error) and never USB 2's enable and suspend changes, which a USB 3 hub refuses; a device behind a USB 3 hub is SuperSpeed - its port status's bit 9 is the port's power there, which USB 2's reading took for "low speed". A USB 3 hub's USB 2 half is a hub of its own on the USB 2 root port, driven as before.

QEMU has no USB 3 hub, so this is checked on the simulator only: it got a USB 3 hub (`make::ss_hub`) that stalls a USB 2 hub descriptor, refuses USB 2's port features, insists on SET_HUB_DEPTH before its ports are touched, reports USB 3's port status, and takes only SuperSpeed devices.

## How I checked it

On MaK-WSL, under the test lock (KVM for the PC):

| Test | Result |
|---|---|
| host tests, `usb` | 37 passed: `class`'s 3 (every message round-trips and none cut short decodes; nonsense refused; a stick reaches only its own endpoints and buffer), two sticks both configured and kept apart, the USB 3 hub on a root port (depth 0, its stick SuperSpeed at route 2), a USB 3 hub behind a USB 3 hub (depth 1, route 0x31), hub depths. The two hub tests fail with the old code (asked for a USB 2 descriptor): checked |
| host tests, `devices`, `servicefile` | 5 and 11 passed |
| `usb64-test` | passed the first time; then failed once on the q35 machine (bug 2), and passed twice after its fix |
| `stick64-test` | failed once (bug 3), passed after its fix |
| `power64-test`, `handles64-test`, `boot64-test` | passed (with bug 1's fix) |
| `aarch64-pci-test`, `aarch64-handles-test` | passed: on AArch64 too the stick on xHCI is the disk, through `usbstorage` |
| `kill64-test` | failed in a later full `make test64` (bug 4); passed after its fix: all five machines recovered, the stick 36 writes acked, 1 tried again, all on the disk as written |

`usb64-test`'s stick machine now types everything on a USB keyboard on the same controller as the stick: the stall restarts `usbstorage` alone ("[init] usbstorage ended with code -1001 - restarting it"), `usb` starts once ("[usb] xHCI" once), neither `usb` nor `usbhid` stops, the new `usbstorage` is handed the stick again and starts it, and the keyboard types every step after it. The PC machine has a second stick: "[usbstorage] port 4: disk ... ready - another stick, not the disk".

## Bugs

### Bug 1: init's "started:" line cut short on a machine with USB

- **Evidence:** reading `usb64-test`'s stick log after its first pass: `[init] started: registry display wm term usb usbstorage fs ... kbd usbhid p; supervising` - the last name cut to "p". `power-test.sh` looks for `power; supervising` at the end of that line, and the PC machines of `power64-test` have an xHCI controller.
- **Cause:** init writes the line into a 128-byte buffer, and a full write stops where it is; the two class drivers' names (17 bytes) took it past 128.
- **Fix:** 256 bytes (`user/src/bin/init.rs`), with a comment saying why.
- **Proof:** `power64-test` passed with the fix, and the stick machine's line ends "... usbhid power; supervising".

### Bug 2: the first key typed on a USB keyboard lost (q35)

- **Evidence:** `usb64-test`, second run: "FAIL: build/usb-64.q35: the line typed on the USB keyboard did not arrive". The log has `cho typed on usb` - the line's first key, "e", gone. The test types once it sees "[usb] port 5: keyboard (0627:0001, high speed) ready".
- **Cause:** that line is `usb`'s, written as it hands the keyboard over - before `usbhid` has it (on q35 under UEFI `usbhid` starts after `usb` has enumerated). A report that comes before `usbhid` is welcomed is dropped by it as meant for "its last life". Before K78 the program that said "ready" was the one decoding the keys.
- **Fix:** `usbhid` says when a keyboard (or mouse) is its own - "[usbhid] port 5: keys from 0627:0001" - and `usb-test.sh` waits for that line (its four `see:` steps).
- **Proof:** `usb64-test` passed twice after it.

### Bug 3: a stick that is the disk answered "nothing in the drive" at boot

- **Evidence:** `stick64-test`, the BIOS boot from the stick: "FAIL: build/stick-64.bios: fs did not find the TaajFS partition". The log: "[fs] no disk (nothing in the drive): files in memory only", then, after it, "[usbstorage] port 1: disk ... ready".
- **Cause:** `usbstorage` served the disk's requests from its start - before `usb` had enumerated the stick and handed it over - and with no stick it answers "no medium", as it must for a machine with none. Before K78 one program enumerated first and served after.
- **Fix:** `usbstorage` serves no disk request until `usb`'s Welcome - which comes after `usb` has enumerated what was plugged in at boot - and takes everything `usb` has said (the Welcome's sticks right behind it) before the next disk request.
- **Proof:** `stick64-test` passed after it (BIOS, UEFI and the CD).

### Bug 4: kill64-test looked for the stick's driver under its old name

- **Evidence:** a full `make test64` of a branch built on this one (shell-1), 2026-12-03: "FAIL: usb: was not asked three times to die mid-write". `build/kill64.log.usb` has all three: "[usbstorage] asked to die in the middle of the next write to sector 0", "... write 17 from now", "... sector 8"; each "[usbstorage] dying mid-write, as asked", "[init] usbstorage ended with code -1000 - restarting it", and every acked file read back as written. The stick recovered; the test looked for "[usb]".
- **Cause:** `kill-test.sh` (TheKernel) names the killed program after the driver - `usb` for the stick's PC. Since K78 `usb` is the bus's driver and the stick is served by `usbstorage`, the one `disk crash` reaches. Its K77 checks were wrong for the stick too: a class driver holds no handle of the controller's, so killing it leaves the xHCI controller's DMA on - as it must, with the keyboard and other sticks on the same controller.
- **Fix:** `kill-test.sh` looks for the program that serves the disk - `usbstorage` for the stick - and for the stick checks instead that the bus's driver did not end and the controller's DMA was never switched off (TheKernel d9df6da).
- **Proof:** `make kill64-test` on this branch passed: "usb: killed mid-write 3 times and restarted; 36 writes acked, 1 tried again; all on the disk as written", with no "[init] usb ended" and the controller's DMA never off.

## What is still missing

- **A second stick as a disk.** Every stick is started and named; only the first is served (the system has one channel for a stick's disk). Serving the others needs the disk manager to give them channels and names (K12/K76's targets do it for SATA and NVMe).
- **More class drivers:** a hub's own class driver is not needed (hubs are the bus's), but audio, network adapters and HID beyond the boot protocol (tablets, game pads) are still "not driven".
- **USB 3 hubs on real hardware:** checked on the simulator only (QEMU has none).
- **A hub behind a hub in a boot test** (QEMU's usb-hub can be nested): still only in the simulator.
- **K?-cat-stall** (`devices-irq-dma`) was not seen in this branch's boots (`boot64-test` once, and the PC machines of the USB tests).

## Testing note

- `usb64-test`: the tests wait for `usbhid`'s "[usbhid] port N: keys from 0627:0001", not `usb`'s "keyboard ... ready" (bug 2). The sticks are `usbstorage`'s: "[usb] port N: a stick (...) - to usbstorage", then "[usbstorage] port N: disk "QEMU QEMU HARDDISK" ... ready" (a second: "... ready - another stick, not the disk"). The stick machine's `disk stall` restarts `usbstorage`, not `usb`; the keyboard typing the steps is a USB one on the same controller.
- `stick64-test`: the stick is named by `usbstorage`.
- At poweroff with a stick as the disk: "usbhid kbd shell fs usbstorage usb" in that order.
