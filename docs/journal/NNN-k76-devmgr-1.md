# k76-devmgr-1: the device manager's table is data - drivers.table, read when init is built

*Journal entry · MaK-WSL, 2026-12-25. K76 (claimed by MaK-WSL, mail 561). TheTaaJ: devices/drivers.table, devices/src/table.rs, devices/src/lib.rs, user/src/bin/init.rs, kernel/kernel64/scripts/devmgr-test.sh, Makefile (devmgr64-test), docs/items/era-15.md, docs/lanes.md. TheKernel: the new boot script only.*

## Why

K76 asks for a device manager in user space: a table of drivers matched by class and ids (and by device-tree name on AArch64), one driver per device, several devices of a kind, restarts - and init's fixed slots and hand-numbered handles gone. Much of it was built before this step (searched first: `git log --all --grep=K76`, the row in docs/items/era-15.md):

- the table itself, entry 260 (`devices-manager`): the `devices` crate's `DRIVERS`, which replaced init's chains of `if`s;
- several disks (entry 290/291), two cards (K57), two USB controllers (entry 822);
- restarts with the same device: init's supervisor restarts every driver service with the handles it keeps (`kill64-test` kills blk, ahci, nvme, usbstorage and nic mid-I/O since K82).

What was left: the table was Rust code (`pub const DRIVERS: &[Driver] = &[...]`), not data; init's places for devices are still fixed (`card`/`card2`, `usb`/`usb2` with hand-numbered startup handles, `target.in`, `.2`, `.3`); and "a manager program of its own". This step makes the table data, with every rule about it checked when it is built, and a boot that shows several devices of a kind and a restart on the same device. The fixed places are the next step (below).

## Design

**The table is a file**, `devices/drivers.table` - the drivers' manifest. Two kinds of line:

    kind NAME MOST                      how many devices of a kind are driven
    driver NAME KIND DMA-PAGES MATCH    pci-ids VENDOR ID... | pci-class C S I |
                                        pci-subclass C S | pci-list LIST | mmio KIND

The first matching row wins, as before. `pci-list` names a driver's own list of models where a row could not hold it: `intel-card` (e1000's models, matched by `e1000::model`), `intel-i219` (K5), `lpss-i2c` (76 Serial IO ids, `hid::designware::lpss::IDS`). The file's own comments say why each row's DMA size is what it is.

**Read when init is built, not at boot.** `devices::table::parse` and `check` are `const fn`s; `devices::TABLE` is a `const` that calls them on `include_str!("../drivers.table")`. A row that cannot be read, or that breaks a rule, is a compile error with the reason - and a second one showing the line itself (a `const` panic cannot format a line number, but it can print a `&str`):

    error[E0080]: evaluation panicked: an unknown match: not pci-ids, pci-class, pci-subclass, pci-list or mmio
    error[E0080]: evaluation panicked: driver nvme     disk 286 pci-clas 01 08 02

So a mistake in the table stops `make user64`/`make user-aarch64` (and every host build of the crate), never a boot. It also keeps everything init used: `&'static Driver` rows, `Kind::most` still a `const fn` (init sizes `INPUTS_MAX` with it), no allocation and nothing parsed at boot. `Match::PciIds` now holds its ids in the row (`table::Ids`, up to 8) instead of a `&'static [u16]`.

**What `check` holds the table to** (each one a reason the build stops):

- one DMA size and one kind per driver, on all its rows;
- no row hidden by an earlier one: a device number on two `pci-ids` rows, a class on two rows, a class under an earlier subclass row, a `pci-list` or virtio kind twice;
- each driver's DMA pages equal to what its source lays out (`BLK_DMA_PAGES`, `AHCI_DMA_PAGES`, `NVME_DMA_PAGES`, ..., computed from the drivers' `layout` modules as before) - a row with fewer pages would be a driver writing past its memory;
- the class-matched drivers' rows equal to their crates' `CLASS`/`SUBCLASS`/`INTERFACE` (ahci, nvme, xHCI, sdhci, HD Audio), and rtl8168's ids equal to `rtl8168::DEVICES`;
- each kind's MOST within init's places: disks exactly 1 + `TARGETS` (the installer's three names), USB exactly `usb::class::controllers::MOST` (the class drivers number slots by it), cards and screens at most two, inputs at most hid's four (`DEVICES_MAX`), sound, test and console one.

The last rule is the honest limit of this step: the counts are data, but a count above init's places would leave a device taken and never started.

**init** asks the table as before, and now says which row took each device, once per device:

    [init] device 00:04.0 (1af4:1001): blk, disk 2 of 4 (drivers.table)
    [init] device at 0xa003e00 (virtio kind 18): hid, input 1 of 4 (drivers.table)

With several of a kind it shows which place each got; after a restart, that the driver got the same device.

**Why the manager stays in init** (the brief allowed either). A device manager program of its own would have to hold every device handle the kernel hands out (it receives them, and gives each to its driver), the DMA memory init keeps for each through `keeper` so that a restarted init - and a restarted driver - gets the same, and the supervisor's restart of drivers (K88's code, TheJat-WSL's). Split off, it would be a second process with every device's handle, and init would still have to hold the service channels the drivers serve; nothing would be confined that is not confined now - the capability each driver gets is the same either way. What makes it a manager is that its policy is one table, as data, that init only follows: that is this step. If the manager later needs to run apart (hot-plug of PCI devices, K-later), the `devices` crate is already the whole policy and moves with it.

## Security

Unchanged capabilities: each driver gets exactly what it got before - its device handle (configuration, its BARs, its interrupts: K75's DEVICE handle), its DMA memory of the size its row says, and its service's channels. The table only says *which* program and *how much* DMA; a row cannot grant a handle, a BAR or a channel. The new checks make the one dangerous mistake in the table - a DMA size below the driver's layout - a build failure instead of a driver that would write beyond its memory (into nothing mapped, as the IOMMU and the DMA handle bound it, but a broken device all the same). `drivers.table` is built into init; nothing at run time reads or changes it.

## Bugs

1. **The mutation test first called three of its own mutations "changed answers only" that `check` in fact refuses** - "the virtio card as a disk", "e1000 given the I219s' list", "vsound's virtio kind as blk's".
   - **Evidence:** `cargo test` in devices/: "the virtio card as a disk: refused (Error { line: 0, what: "a driver whose rows give different kinds" }), though nothing but the pinned answers should catch it"; then the two others, refused by the overlap rules.
   - **Cause:** the expectation in the test, not the code: each of those breaks a rule of `check` (a driver of two kinds; a `pci-list` or virtio kind on two rows).
   - **Fix:** marked REFUSED; the test says for each mutation which of the two must catch it, so that a rule taken out of `check` shows as a failure (it did: hand mutations M1, M2, M5 below).
   - **Proof:** 174 tests pass in devices/.

2. **A hand mutation of the matching code survived: `pci-ids` rows matched any vendor's device with the right number.**
   - **Evidence:** with `Match::PciIds(_vendor, ids) => ids.contains(pci.device)` (M4), all 174 tests passed.
   - **Cause:** no test device had a virtio or bochs device number under another vendor.
   - **Fix:** two such devices in the pinned answers (1b36:1000, 1b36:1111 -> None).
   - **Proof:** M4 again: `the_real_table_reads_and_agrees_with_the_drivers` fails.

## Tests

Host (devices/, `cargo test`, part of `make` host tests; `cargo clippy --all-targets` has nothing on the new code):

- `table::tests::the_real_table_reads_and_agrees_with_the_drivers`: drivers.table parses and passes `check`, has 20 rows, and what it gives every known device (32 PCI functions, 7 virtio kinds), every row's DMA and every kind's MOST equals a pinned list written from the table as it was in Rust (entry 260).
- `table::tests::a_tables_form_is_checked_line_by_line`: 21 malformed lines, each refused with its reason and line; a missing kind; comments, tabs, CRLF; more rows than ROWS_MAX.
- `table::tests::every_hand_mutation_of_the_table_is_caught`: 26 mutations of the real table (DMA sizes, classes, ids, kinds, counts, rows removed, a row hidden), each refused by `check` or changing a pinned answer, as the test says it must.
- The tests of entry 260 (matching, `Taken`'s slot counting) unchanged and passing.
- Hand mutations of the code, each run and undone: M1 the layout check off, M2 the id-overlap check off, M5 the card bound raised to 3, M6 a missing kind allowed - each fails a table test; M3 `Taken::take` off by one - fails three slot tests; M4 vendor ignored - survived, then caught (bug 2).

Builds: `make user64` and `make user-aarch64`, no warnings.

Boots (each `flock /tmp/taaj-test64.lock nice -n 19 make ...`, one at a time, KVM):

- `devmgr64-test` (new): **passed**, first run (21m54s with the wait for the lock). init's lines: `00:03.0 (1af4:1001): blk, disk 1 of 4`, `00:06.0 ... disk 2 of 4`, `00:07.0 ... disk 3 of 4`, `00:04.0 (8086:100e): e1000, card 1 of 2`, `00:05.0 ... card 2 of 2` (and bochs, vconsole); `install --list` showed both empty disks; after `service kill card2`: `[init] card2 ended with code -1001 - restarting it`, then `[e1000] Intel 82540EM at 00:05.0: address 52:54:00:12:34:57` again - the same device and MAC - and the second network's router answered through it; the first card's e1000 started once.
- `boot64-test`: **passed** (3737 s, most of it waiting for the lock). Its log has the new lines for its four devices (bochs, e1000, blk, vconsole).
- `aarch64-test`: **passed** (all its boots); its virtio disk in memory is now said as `[init] device at 0xa003e00 (virtio kind 2): blk, disk 1 of 4 (drivers.table)`.
- `kill64-test` (the drivers killed mid-I/O, K82): **passed** - blk, ahci, nvme and usbstorage each killed 4 times mid-write and restarted with every acked write on the disk; nic killed mid-send and restarted with both downloads whole; blk and nic in the same run.
- Not run in this step: `usbtwo64-test`, `install64-test`, `net64-test` - queued one at a time behind the shared test lock, which other sessions held for hours that day; they are for the branch's night test. (`devmgr64-test` covers several virtio disks and two cards; matching is unchanged for every device in the pinned list, xHCI and NVMe among them.)

## Left (K76's next step)

- **One place per (kind, number).** init's fixed places go: `card`/`card2`, `usb`/`usb2` (each with its own service file and hand-numbered startup handles, "always the seventh"), `target.in`, `.2`, `.3`. One service per kind with an instance number, its channels made from the table's MOST - so that raising a kind's MOST is a change of the table alone, and `check`'s bounds on init's places go with them. More than two USB controllers come with it (the loop over controllers x class drivers agreed with TheJat-WSL, mails 388/292), and the class drivers' handle numbers.
- **AArch64's device tree by name**: today virtio devices in memory are matched by virtio kind (`mmio`); a `dt-compatible` match is for devices that are not virtio (none driven yet).
- The supervisor's restart is K88's (TheJat-WSL's); this step only shows that a restarted driver gets the same device.

## Testing note

On the host: `cd devices && cargo test` - 174 tests. To see the build stop on a bad row, change `kind usb 2` to `kind usb 3` in devices/drivers.table and run `cargo build`: "evaluation panicked: kind usb: usb::class::controllers::MOST, which the class drivers' slot numbers are made of".

The boot: `make devmgr64-test`. By hand, boot a PC with two more virtio disks and two e1000s:

    qemu-system-x86_64 ... -drive file=a.img,format=raw,if=none,id=t0 -device virtio-blk-pci,drive=t0 \
        -drive file=b.img,format=raw,if=none,id=t1 -device virtio-blk-pci,drive=t1 \
        -netdev user,id=n0 -device e1000,netdev=n0 -netdev user,id=n1,net=192.168.7.0/24 -device e1000,netdev=n1

The log shows `[init] device ...: blk, disk 1 of 4 (drivers.table)` to `disk 3 of 4` and `e1000, card 1 of 2`, `card 2 of 2`. At the shell, `install --list` lists both empty disks at their sizes. `service kill card2`: init says `card2 ended with code ... - restarting it`, and a new `[e1000] Intel 82540EM at BB:DD.F: address ...` line with the second card's address and MAC; `ping 192.168.7.2 3` is answered through it.
