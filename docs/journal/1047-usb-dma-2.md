# The USB stick's lent path booted behind the IOMMU (usb-dma-2)

*Journal entry #1047 · MaK-WSL/sched (the devices lane's K80), 2026-12-18. On `usb-dma-1` (a4548a041).*

## Why

`usb-dma-1` made USB sticks move their data in the client's own memory: usbstorage lends the memory object to usb, which maps it for the xHCI controller through the IOMMU. But no boot took that path. `usb64-test` and `usbtwo64-test` have no IOMMU, so usb answers "never here" and they cover only the copying fallback. `usb-dma-1`'s testing note left the lent path "once a `DISK_ON=usb` boot exists".

`iommu-test.sh` is TheJat-WSL's script. Their yes (mail 296): "**iommu-test.sh with DISK_ON=usb:** yes, please add it yourself. It's your check, and I'm in the run's window. Copy sdhci-k80-1's DISK_ON=sdhci shape."

## What changed

- **`kernel64/scripts/iommu-test.sh` (TheKernel): `DISK_ON=usb`.**
  - The machine is the same q35 with VT-d and edu. Its only disk is a USB stick: `-device qemu-xhci,id=xhci` and `usb-storage` on `xhci.0`, holding the test disk.
  - With no other disk, usbstorage serves the one stick as the system's disk, as kill-test.sh's usb PC relies on. So the start line looked for is usbstorage's choice, `[usbstorage] port N: the system's disk`.
  - The common checks apply as for every controller:
    - the unit found;
    - translation on;
    - `disk check` passing, and files read and written back;
    - edu's four checks;
    - exactly one refused DMA, edu's.
  - **`[block] clients' memory mapped for the device through the IOMMU (K80): no copies` is required, as for every controller.** For usb it means more than elsewhere. block_service prints it (`direct_works`) only after a request that went through `transfer_lent` - usbstorage's `Lend` answered Ok(1), and the bulk transfer ran in the mapping - and ended OK.
  - **New, for usb only: none of the copying fallback's lines may appear.**
    - usb's `[usb] no IOMMU for the controller: sticks' requests copied through the buffer`;
    - usbstorage's `[usbstorage] usb cannot map clients' memory for its controller: requests copied`;
    - `[usbstorage] usb did not take back a client's memory` (an `Unlend` unanswered).
    - The first two would mean the lend path was given up after one success. The third would mean a mapping left open.
- **Makefile: `iommu64-test` runs the usb boot alongside the sdhci one and the nvme one,** on its own test disk (`iommu64.log.usb.disk`, the ordinary size), logging to `iommu64.log.usb`.
  - The target waits for both background boots, each status kept, before it gives its answer, so a failed sdhci boot cannot leave the usb one running.
  - No new target: `iommu64-test` is in the full test's parts already, so the usb boot runs wherever the sdhci one does.

## Bugs

None found in the code. One choice was made to avoid a false failure: the usb boot gets its own test disk. Each boot copies its disk to `DISK.iommu` and writes there, so two boots handed the same disk would write the same file.

## Tests

- `sh -n kernel64/scripts/iommu-test.sh`: the syntax is good.
- `make -n -o iso64 -o cprogs64 -o tfstool-rs iommu64-test` shows the three boots: sdhci, usb and nvme, each with its own disk and log, and the waits.
- Each log line the script looks for or forbids was taken from the code on `usb-dma-1`: user/src/block_service.rs (`direct_works`), user/src/bin/usbstorage.rs (the choice of the system disk, the fallback, the unanswered `Unlend`) and user/src/bin/usb.rs (no IOMMU).
- Not booted: the night tests are TheJat-WSL's.

## What is still missing

- The same boot on AMD-Vi (`IOMMU=amd`, `iommu-amd64-test`), which runs blk and ahci. Its first boot should be the VT-d one.
- A stick behind a hub, and two sticks lending at once (each its own `Lend`): usb holds one lent mapping per stick. This boot has one.
- AArch64: usb behind the SMMU (`aarch64-pci-test.sh` with `SMMU=1` boots a usb stick but doesn't require the line).

## The goals

Speed: the disk's data is no longer copied twice per request on a stick, and this boot proves it. Security: the controller reaches only the lent pages, the edu checks keep proving that every other DMA is refused, and a mapping left open would fail the boot.

## Testing note

- `iommu64-test` (q35, UEFI, VT-d): its usb boot (log `build/iommu64.log.usb`) must say "[block] clients' memory mapped for the device through the IOMMU (K80): no copies", pass `disk check` and the files step, and show no "[usb] no IOMMU", no "usb cannot map", no "did not take back", and one refused DMA only (edu's). The sdhci and nvme boots as before.
