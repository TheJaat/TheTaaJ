# big-usb-fault-1: a disk cache that loses writes in faults64 (K214), and USB 2.0's EHCI controller under the device manager (K76)

*Journal entry · TheJat-WSL, 2026-12-26. On stack-night-1 (caa700246). TheKernel at stack-night-1's cc28ac63, unchanged. Two items, a commit each.*

## Before starting (no rework)

- **K214**: its row (docs/items/era-25.md) names faults64's first two steps, done: `soak-1` (entry 382) and `soak-faults-1` (828), and disk-gone-1 (835) added `gone`, `fails` and `worn`. "A disk whose write cache loses writes" was under 382's Not done: "a block filter, such as a qemu-nbd backend that holds writes until a flush". No branch had started it (`git branch -r | grep -i fault`: `fault-cost-1` is page-fault costs). TheJat-WSL's mail 509 lists it second among the leftovers.
- **K76**: its row (era-15) is the device manager. EHCI/UHCI is mail 509's "design leftovers ... K76 EHCI/UHCI". Journal 088 chose xHCI alone ("UHCI/OHCI/EHCI: older PCs only"); 260 and the devices table gave an EHCI controller no driver (a host test and a table mutation said so). No branch had EHCI or UHCI code: `usb-*`, `k83-usb-two-1`, `k76-devmgr-1/2` and `platform-dev-1` are xHCI, the table, and init's places. `k76-devmgr-2`'s usb-many-test has an EHCI controller only as one that gets no driver.
- **platform-dev-1 not merged in.** The brief said to merge it first if the device manager is touched. Merged into stack-night-1 it conflicts in 15 TheTaaJ files (init.rs, power.rs, the power IDL and protocol, abi.lock, servicefile, aml's tests, fake-ssdt.py, ...), the bootloader, and TheKernel in 9 (abi, device.rs, devices.rs, ipc.rs, paging.rs, ...): a stack merge of two lanes' work, not this lane's. The device manager is touched here by two lines of `devices/drivers.table` and the class rule in `devices/src/table.rs`; platform-dev-1 changes the same file's `kind usb` count and adds a `dt` row elsewhere, so a merge of the two meets in at most one comment.

## K214: a disk whose write cache loses writes

### Why

Every disk in faults64 is a `cache=unsafe` file: when QEMU is killed, everything the guest wrote is in the image, as on a disk with no write cache. A real disk answers a write once it is in its cache and keeps it only once a FLUSH has put it on the medium. At a power cut, what was in the cache is lost, and the part it had already written out is a random part, in no order the guest chose. Some disks also answer FLUSH before they are done. TaajFS's flushes, and its version-22 commit record (j115-3: a commit that did not land whole is passed over), were tested only against what the guest wrote, in order.

### What was built

- **`tools/wcache.py`**: a disk with a write cache, as a small NBD server that QEMU's `nbd` driver connects to over a Unix socket (`-drive driver=nbd,server.type=unix,...,cache=writeback`). The guest's virtio disk then offers a write cache (VIRTIO_BLK_F_FLUSH), and blk says so at its start.
  - Writes are answered at once and kept in memory. Reads see them.
  - A FLUSH, or a FUA write, puts them into the image file.
  - `cut` is the power cut. Each write still cached reaches the image with chance ½, in the order it came. The rest are lost.
  - `lies=N`: the cache answers its last N FLUSHes before it is done. Their writes, FUA ones too, are lost at the cut like unflushed ones.
  - `Cache` has no sockets; `Server` serves one QEMU in a thread. It speaks the fixed newstyle handshake (OPT_GO, or EXPORT_NAME) and refuses structured replies and extended headers, so QEMU 10 uses simple replies.
- **faults64's two new kinds** (`tools/faults.py`; `tools/taajmachine.py` takes a `drive`):
  - **`cache`**: the honest cache, then the power cut at a random moment of killcheck's writes. As for `power`, every acked file must be on the image exactly as written, fsck must find the volume clean, and it must boot again. TaajFS answers a change only after its commit's flushes, so nothing acked may be lost.
  - **`lies`**: a cache that lies about its last two FLUSHes. Two, because a commit is tree, FLUSH, superblock, FLUSH: losing only the last flush's writes never splits a commit's tree from its superblock. Acked files may be lost to the lie; no filesystem can keep them. What must hold:
    - every acked file that reads without an error is exactly as written. tfstool reads through the same `taajfs` code as the file service, so wrong bytes there would have reached a program. That is the silent corruption this kind looks for;
    - a commit that did not land whole is passed over, or fsck reports the damage ("detected");
    - the machine boots again from the volume.

    The run's line says what the lie cost and what fsck said of the slots.

    Both kinds are in faults64's default list, so the user's 500 runs pick them as they pick the others.

### What TaajFS does on the next mount

From the runs below, the lies runs whose lost writes reached a commit's tree show it:

    faults: run 4 (seed 5): lies: cut after 91 acked, 4 of 6 cached writes lost: recovered, 2 acked lost to the lie; fsck: slot A: valid, generation 445, version 22 - passed over: its commit's record does not hold (cut short by a power cut, or a block it wrote damaged since)

The newest superblock landed but blocks its commit wrote did not. The commit record's checksums (`check::record_holds`) do not hold, so the mount and fsck take the slot before it. That tree is whole and the volume is clean. The two files acked after it are gone, never wrong. In the other lies runs the lost writes were the last commit's alone, and the older slot was taken without anything to pass over. No run found a wrong byte.

The honest cache never held more than 3 writes at a cut. TaajFS flushes at every commit and the file service commits each batch of requests, so little is ever unflushed. Every acked file survived.

## K76: EHCI, the USB 2.0 controller

### Why

Before this, usb drove xHCI alone. A PC from before about 2012, and QEMU's `usb-ehci` and ICH9 machines, have USB 2.0's EHCI with UHCI (or OHCI) companions for full and low speed. The devices table gave them no driver, so a keyboard or stick there did nothing.

### What was built

- **`usb::host`** (usb/src/host.rs): what the older controllers share.
  - `Host` is a controller seen as addressed devices and pipes. It has ports (connected, changed, reset), control transfers, interrupt IN pipes (queued and polled), bulk transfers, and a toggle reset.
  - `enumerate` runs over any `Host`:
    1. the first 8 bytes of the device descriptor at address 0;
    2. SET_ADDRESS, then the recovery interval;
    3. the device and configuration descriptors (the same `usb::device` parsing as xHCI's);
    4. a boot keyboard or mouse is configured, set to the boot protocol and to idle; a stick is configured;
    5. a hub, or anything else, comes back with the reason it is not driven.
  - UHCI is to be the second `Host`.
- **`usb::ehci`** (usb/src/ehci.rs): EHCI 1.0 as a `Host`, all of it in one DMA region from the device manager.
  - The periodic frame list: 1024 entries, all pointing at a chain of interrupt queue heads (S-mask frame 0, so each is polled every millisecond).
  - The async ring: a head QH (H bit, halted overlay) linked to itself. The control QH is linked in for each control transfer and unlinked after it, through the async-advance doorbell, so the controller drops its cached copy before the QH is written again. Bulk QHs are linked in once.
  - Each QH has four qTD slots, and a 64-byte IN buffer for its reports. Control transfers use the toggle from each qTD (DTC=1); bulk and interrupt keep theirs in the overlay (DTC=0).
  - A bulk transfer is one qTD at a time, at most five pages. One that never ends (BULK_WAIT) is taken back: unlinked, its qTD deactivated, its overlay emptied with its toggle kept, and linked again. usbstorage then sees TimedOut and resets the stick, as on xHCI.
  - Port routing: CONFIGFLAG=1, ports powered. A reset port that came up enabled is high speed. A low-speed device (K state before the reset) or a full-speed one (not enabled after it) is handed to the companion by setting PORT_OWNER. Without companions (QEMU's `usb-ehci`) the port is said not driven.
  - CTRLDSSEGMENT is set for 64-bit controllers, so the DMA region may sit above 4 GiB inside one 4 GiB segment.
- **usb's EHCI loop** (user/src/bin/usb/legacy.rs; usb.rs comes here for an EHCI controller's description). The class drivers are untouched: usbhid and usbstorage get the same `Attached` / `Report` / `Bulk` / `ClearStall` / `Reset` messages as from xHCI. A device's "slot" is its address, and its endpoint numbers are xHCI's (`host::dci`).
  - usbstorage's `Lend` is answered "never here", so it copies through usb's buffer, as on xHCI without an IOMMU.
  - Keyboards and mice are polled at least every tick, on the controller's interrupt or its timeout.
  - A device not driven keeps its address until its port changes, so no other device is given the same one meanwhile.
  - Power's policy is read and not followed (no selective suspend here).
- **The devices table**: a row `driver usb usb 101 pci-class 0c 03 20`. A driver's rows are now checked against all the classes the driver drives, not one. A row that matches none of its driver's classes is still refused, and the mutation tests say so: xHCI as OHCI, EHCI as UHCI, usb's DMA on its EHCI row only. UHCI and OHCI still get no driver (`what_has_no_driver_gets_none`).
- **`make ehci64-test`** (tools/ehci-test.sh), in test64. Three machines:
  - `usb-ehci` with a keyboard and a stick beside the virtio disk: typed on, the stick served as usb.disk, a second keyboard plugged in, typed on and pulled out.
  - The same with the stick as the system's only disk: fs mounts TaajFS from it, `cat welcome; cp welcome copied; cat copied`, poweroff, and the copy read off the stick's image on the host. Every block goes through EHCI's bulk QHs.
  - ICH9's EHCI with three UHCI companions: a full-speed keyboard plugged in is handed to the companion once, and the PS/2 keyboard still types.

### Not done

- **UHCI** (`piix3-usb-uhci`, ICH's companions) is not driven. It is the next `Host`: I/O ports in BAR 4, a 1024-entry frame list of TDs and QHs, one TD per packet (so bulk transfers are long TD chains). The table's UHCI row comes with it. So a full- or low-speed device on an EHCI port is handed over and then not driven, and the boot test checks only the hand-over. The brief's "keyboard and stick on UHCI" boot is not run.
- OHCI (other vendors' companions) is not driven either.
- Hubs on EHCI: said not driven. Driving them needs hub class requests, and transaction translators (split transactions, the QH's hub address/port and C-mask) for full/low-speed devices behind a high-speed hub.
- Only boot-protocol keyboards and mice, and Bulk-Only sticks. Not driven on EHCI: report-protocol HID (tablets, gamepads), serial and network adapters, radios, audio (isochronous: iTDs), and UAS.
- The BIOS hand-off through EECP's legacy-support capability (USBLEGSUP): QEMU has no SMM owner. A real PC with BIOS USB legacy support needs it before HCRESET.
- Selective suspend, and the IOMMU's lent memory (usbstorage copies).
- Real hardware: tested in QEMU only (usb-ehci, ICH9 EHCI).


## Bugs

- None found in TaajFS by the new fault kinds (11 runs, below).
- Found in this lane's own code before commit:
  - wcache: a settled write stayed in Python's file buffer, so the image looked unchanged.
  - EHCI: a high-speed device's endpoint 0 of 8 bytes was refused (USB 2.0 says 64, but QEMU and xHCI's path accept 8-64).
  - usb's EHCI loop: a device that was not driven gave its address back while it still answered at it, so the next device got the same address. It is now held until the port changes.
  - ehci-test: the first version counted the poweroff's "usb ended on SIGTERM" as a failure, and typed into a keyboard that was not driven.

## Testing note

- Automated: `python3 tools/wcache_test.py` (12 tests: the cache, and its NBD server spoken to as QEMU speaks). `make faults64 FAULTS_KINDS=cache,lies` for the new kinds alone; the default list includes them.
- Run here (KVM):
  - `make faults64 FAULTS_RUNS=6 FAULTS_KINDS=cache,lies`: 6 of 6 recovered (cache 5, lies 1, the lies run passed over its newer slot).
  - `make faults64 FAULTS_RUNS=5 FAULTS_KINDS=lies SOAK_SEED=20`: 5 of 5, with 0 to 3 acked files lost to the lie each; seed 24 passed over its newer slot.
- Mutants: 10 hand mutants of wcache.py, each applied alone, all caught by wcache_test.py after one test was added (a lying cache's FUA write lost at once).
- Reviewed: the whole diff re-read. A first version counted wrong bytes as no failure when fsck also reported damage; but tfstool reads through the file service's own code, so a program would have been handed them. Changed: any acked file read without an error and not as written fails the run.
- K76, automated: `cd usb && cargo test ehci`. That is 14 tests against an EHCI simulator (usb/src/tests/ehci.rs) that panics on what real hardware would punish:
  - a QH changed while the controller may cache it (no doorbell since it was unlinked);
  - a toggle out of step, a qTD crossing its five pages, page pointers not page-aligned;
  - a request to a device in its set-address recovery interval;
  - a port reset shorter than 50 ms.

  The tests cover: the start; keyboard and mouse sharing the frame list; full and low speed handed to the companion, or said not driven without one; a stall and a transaction error; a stick started, written and read back (96 KiB); a stalled data step cleared, with the toggle at DATA1; a bulk transfer that never ends taken back; a short data step; buffers across pages; a hub and a tablet found and not driven. `cd devices && cargo test` (235 tests): the table's EHCI row and the class-rule mutations. `make ehci64-test` (in test64).
- K76, run here: `make ehci64-test` passed (all three machines). `make usb64-test` passed, so xHCI is unchanged. `make quickboot64-test` passed (the shell in 1.68 s).
- K76 mutants: 16 hand mutants of ehci.rs and host.rs, each applied alone with the EHCI tests run, then restored. 10 of 16 were caught at first. The 6 that lived each got a test or a stricter simulator rule (page alignment, the short IN, the toggle after a halt, IOC on interrupt qTDs, the halted queue_in, the recovery interval). 16 of 16 are caught now: no doorbell, page pointers unaligned, five pages from any start, a 20 ms port reset, enabled taken as full speed, a short IN not ended, the toggle kept after a cleared halt, the frame list not written, no IOC on an interrupt qTD, control data on DATA0, no CONFIGFLAG, a timed-out qTD left active, a periodic unlink of the first QH only, a halted interrupt queue not restarted, no boot protocol, no recovery interval.
- Reviewed (K76): the whole diff re-read. Checked:
  - DMA offsets against the layout's bounds (64 QHs × 128 bytes, 4 qTDs each, buffers inside the region);
  - unlink always through the doorbell before a QH is reused;
  - the bulk path refusing transfers outside the stick's pipes and its buffer (`class::bulk_allowed`);
  - handles closed on every message path, `Lend`'s memory given back;
  - port bits written with the RWC bits masked, PED written 0 with PR.

  Found: the held-address bug above. No debug output left.
- For the user's 500 runs: `make faults64 FAULTS_RUNS=500` (all kinds) or `FAULTS_KINDS=cache,lies`. A run that is not recovered keeps its disk and logs: `build/faults64.log.R*`.
