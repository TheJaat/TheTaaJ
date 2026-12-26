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

(See the next commit.)

## Bugs

None found in TaajFS by the new fault kinds (11 runs, below).

## Testing note

- Automated: `python3 tools/wcache_test.py` (12 tests: the cache, and its NBD server spoken to as QEMU speaks). `make faults64 FAULTS_KINDS=cache,lies` for the new kinds alone; the default list includes them.
- Run here (KVM):
  - `make faults64 FAULTS_RUNS=6 FAULTS_KINDS=cache,lies`: 6 of 6 recovered (cache 5, lies 1, the lies run passed over its newer slot).
  - `make faults64 FAULTS_RUNS=5 FAULTS_KINDS=lies SOAK_SEED=20`: 5 of 5, with 0 to 3 acked files lost to the lie each; seed 24 passed over its newer slot.
- Mutants: 10 hand mutants of wcache.py, each applied alone, all caught by wcache_test.py after one test was added (a lying cache's FUA write lost at once).
- Reviewed: the whole diff re-read. A first version counted wrong bytes as no failure when fsck also reported damage; but tfstool reads through the file service's own code, so a program would have been handed them. Changed: any acked file read without an error and not as written fails the run.
- For the user's 500 runs: `make faults64 FAULTS_RUNS=500` (all kinds) or `FAULTS_KINDS=cache,lies`. A run that is not recovered keeps its disk and logs: `build/faults64.log.R*`.
