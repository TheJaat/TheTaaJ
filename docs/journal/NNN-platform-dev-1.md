# platform-dev-1: platform devices from the kernel (abi::device::PLATFORM, 20): device-tree nodes, and the controllers only ACPI describes; the gpio driver; the review's bugs of k76-devmgr-2 and k220-k245-1

*Journal entry · TheJat-WSL, 2026-12-25. Claimed in mail 476, agreed by MaK-WSL in mail 589 (the rules below are its). On k76-devmgr-2 (00bf855b8) with k220-k245-1 (bcf090441) and origin/main (831046758) merged in. This branch replaces both of them in the stack: their seven review findings are fixed here, one commit each, each with a test that failed before its fix.*

*TheKernel: abi/src/lib.rs; kernel64/src/platform_check.rs (new: the rules, host-tested), platform_devices.rs (new: the facts, the grants, the self-test), device.rs, devices.rs, devicetree.rs, ipc.rs, lib.rs, main.rs, mm.rs, programs.rs, tpm.rs, boot_riscv64.rs, arch/x86_64/platform.rs, arch/aarch64/mod.rs, arch/mod.rs; scripts/platform-test.sh (new), qmp-when.py (new), aarch64-test.sh (the pl061 boot), thermal-test.sh (boot 9), hibernate-user-test.sh (boots 5 and 6).*

*TheTaaJ: devices/drivers.table, devices/src/{acpi_pins,lib,power,table,hibernate}.rs, devices/testdata/ssdt-platform.aml (new); hid/src/gpio.rs, hid/src/tests.rs; keyring/src/lib.rs and tests; usb/src/{xhci,class}.rs and tests; servicefile/src/{lib,tests}.rs; idl/power.idl and what it generates (protocols, include/taaj/power.h, docs/protocols/power.md, abi.lock); user/services/{power,gpio (new),i2chid}.service, init.conf, list.rs; user/src/bin/{init,power,i2chid,gpio (new),pl061 (new),usbstorage,hibernate,keyd}.rs, user/src/bin/shell/login.rs, user/src/device.rs; tools/fake-ssdt.py (`--platform`); Makefile (platform64-test); docs/items/era-15.md (K220's row); the review's stale docs (journals 822 and 981, docs/testing-notes.md, docs/who-does-what.md).*

## Before starting (no rework)

- **Nothing of this existed.** `git branch -r | grep -i 'platform\|gpio'`: no branch. The kernel handed out PCI functions, virtio's device-tree places (`mmio`) and the TPM's page, and nothing else (kernel64/src/main.rs, devices.rs). k76-devmgr-2's Not done and k220-k245-1's Not done both stop at the same missing request: a device that is neither PCI nor virtio, named only by the device tree or the AML.
- **The numbers** were checked with MaK-WSL (mail 589): device ops end at OPREGION 19 (k217, MaK's), so PLATFORM is 20; no pushed branch adds a boot-info kind, so "dtnode" is new and `mmio` stays as it is (old inits keep reading it); abi::power's last request was 16, so PLATFORM_DEVICES is 17.
- **What the bases already had and is used as is:** `devices::acpi_pins` (k220-k245-1: the ACPI-only controllers and each touchpad's pin, found by power) and `hid::gpio` (AMD's and Intel Sunrise Point-LP's pin interrupts); k76-devmgr-2's `dt` rows in devices.table, with no message from the kernel to match them yet; i2c-hid-1's i2chid (entry 1278, merged).
- **MaK-WSL's lanes** (K76's next steps, K221's IOMMU, K80) are not touched. The one shared point is the IOMMU: a platform device gets no DMA_MAP, as K221's journal expects.

## Design

**The ask.** `abi::device::PLATFORM` (20) is a device op, valid only on a **platform handle** (`Object::Platform`, a new object). The kernel offers it once, to init, in a "platform" boot message. init keeps it for the device table's `dt` rows and gives a copy to power alone (power.service `grant platform none if platform`, its handle `devices::power::PLATFORM_HANDLE`). A driver only ever gets the device handle that results, never the platform handle: pl061's own handle asking for another node is refused, and pl061 checks that at start.

- **On a device-tree machine** the argument is a node's number from the kernel's own parse. The kernel takes that node's first `reg` range, rounded out to whole pages, and its first interrupt with the trigger and polarity the tree gives. init cannot name an address: `PLATFORM_ACPI` there is refused ("on a machine whose tree names its devices").
- **On a PC** the argument is `PLATFORM_ACPI` (u64::MAX) and `out` holds a `PlatformAsk` (start, size, the line as `op::route`): power's word for what the AML says, which is why only power gets the handle.

**The refusals** (kernel64/src/platform_check.rs, a pure function with host tests; platform_devices.rs gathers the facts). Every refusal is said in the kernel log with its reason and the asker:
- size 0, larger than `PLATFORM_SIZE_MAX` (16 MiB), or wrapping: Malformed;
- not whole pages: Unaligned;
- a page the firmware's map calls usable RAM; the kernel's own pages; a PCI BAR or a PCI host window; another platform grant; the TPM's page; an OpRegion's pages; the LAPIC, IOAPIC and GIC frames; a device the kernel drives itself (its serial port, its RTC, a tree node it uses);
- a line no controller has; a line the kernel keeps (the PC's ISA 0, 1, 4 and 12 wherever the MADT routes them, and GSI 2; the GIC's private lines below 32); a line already held (wired to a driver, routed to a PCI function, or granted).

**The device.** A grant is a `Bus::Fixed` device with its registers as BAR 0 and its line as `WIRED`. Nothing else: no DMA and no DMA_MAP (there is no requester ID for an IOMMU to check), no bus mastering, no configuration space. Once a line is granted, a PCI function's pin is no longer wired to it (`platform_devices::holds_line`, checked in devices.rs).

**The self-test** at every boot (`[selftest] platform: ...`) asks for each refusal on this machine, adding a stand-in where the machine lacks the thing (a TPM, an OpRegion, a grant). Each must be refused for exactly its reason; a free page and line must pass, dry; nothing may be granted meanwhile. On a tree's machine it also asks for an address, and for a node the kernel keeps, through the real ask.

**"dtnode" messages.** The kernel describes every device-tree node with a `reg` that is not virtio's: `abi::DtNodeInfo` (node, flags DT_INTERRUPT 1, DT_EDGE 2, DT_ACTIVE_LOW 4, DT_KERNELS 8, its line, its first range) followed by its compatible list (at most `DT_COMPATIBLE_MAX`, 96 bytes). init says each one: either the kernel's own, a driver's (`dt` row, a place of its kind, asked through PLATFORM), or "no driver". A `dt` row's DMA pages must be 0 (devices.table refuses another number).

**pl061** (a `test` driver, `dt arm,pl061`): QEMU virt's GPIO controller. It reads the PrimeCell ID, sets pin 3 (QEMU's power key, a gpio-keys node) to interrupt on a rising edge, and says each pin that fires.

**The PC side.**
- power asks for every ACPI-only controller `devices::acpi_pins` finds (`platform_ask`: the ranges' union, rounded out to whole pages, and the GSI with its trigger and polarity), says what the kernel answered on its `ACPI-only:` line, and tells drivers what it was granted: `abi::power::PLATFORM_DEVICES` (17) on power.watch. Each granted controller comes as one `PlatformDevice` message (power.idl) with its device handle, then the channel is closed.
- **gpio** (new, `when acpi`) drives the granted GPIO controllers with hid::gpio. It sets each touchpad's pin as its `GpioInt` says, waits on the controller's line, acknowledges the pins that fired, and tells whoever watches a pin.
  - The watch protocol is gpio.pins: WATCH (`W`, pin, controller path or `*`) with the channel the news goes on; FIRED (`F`) on each firing; SERVED (`S`) from the watcher once a level pin's device has been read. A level pin stays masked until SERVED or `SERVED_PATIENCE` (0.1 s).
  - A line that fires 1000 times in a row with no pin pending is let go of, so a storm cannot take a CPU.
- **i2chid** takes AMD's ACPI-only I2C controllers (`Bus::Acpi`, `designware::amd`'s clock, no LPSS reset) beside Intel's PCI ones, and waits on its touchpad's pin through gpio.pins where gpio serves it. Where nothing fires it polls, as before.
- New servicefile facts: `platform` (init holds the handle) and `acpi` (the machine's power is ACPI's).

## Security

The kernel hands out memory that only firmware names, so the rules are MaK-WSL's (mail 589), all of them, and a self-test checks each refusal on every boot. Only init and power hold a platform handle. A driver holding a device handle cannot ask for another one (pl061 checks this at its start, and platform64's boot shows a refused ask for each kind of range). No platform device can DMA: it has neither DMA nor DMA_MAP. The AML's word is still trusted for where a controller is, but it can no longer name RAM, the kernel, another device, or a line someone holds.

## Bugs

1. **init hung on AArch64 asking for its first node** (the virt boot, first run: the log stopped at `device-tree node 0 ... the kernel's own`).
   - Cause: device.rs's `call` matched on `process.handles.lock().get(...)`. The guard lives to the end of the match, and the platform arm went on into `platform_devices::call`, which takes the same lock to insert the new handle: an IrqLock waiting on itself, with interrupts off.
   - Fix: the object is taken out under the lock, and the lock is let go of before any arm calls on.
   - Proof: the virt boot now has `node 1 (arm,pl061) granted to init`, and pl061 runs.
2. **The platform self-test failed on QEMU virt** (`no free page below 2^39 to test with (facts reach 0x10000000000)`): it looked for its free page above every fact, and virt's high PCI window ends at 1 TiB. It now takes the lowest 16-page gap after any fact's end, below 2^39 (the virt boot: `13 refusals, each for its reason`).
3. **i2chid never reached power, and gpio did not either** (platform64, first run: `[gpio] no power.watch to ask`).
   - Cause: both looked up their names with `taaj::services()`, which is the SERVICES startup flag of a program a shell starts. A service file's program has its names at its `grant names` place.
   - This was in i2c-hid-1 (entry 1278, merged): i2chid has never had power's answer on any machine. QEMU has no controller, so no test reached the line.
   - Fix: both use their `grant names` handle (i2chid's 2, gpio's 1). The power.watch handle is now also closed after its one request: it was kept, one handle per ask.
4. **init closed gpio's and i2chid's PLATFORM_DEVICES unread** (platform64, second run: power never said `platform devices: asked`). init passes on only the power.watch requests it knows, and PLATFORM_DEVICES was not among them. Fix: `devices::power::passed_from_watch`, which init uses, with a host test that lists every request a program sends on power.watch.
5. **i2chid's idle loop took a whole CPU** (boot64's one-CPU boot and hibernate-user64's first boot: the log service went silent, settingsd stopped answering, and the log-in found the user list unreadable and said it was damaged).
   - Cause: `idle()` slept `1000 * TICKS_PER_SECOND` at a time, but the kernel refuses a SLEEP over 10 minutes. It returned InvalidArgument at once, so the loop spun.
   - i2chid has done this since i2c-hid-1 (entry 1278) wherever it had nothing to drive, and with bug 3 it always had nothing on a laptop. QEMU did not start it until this branch. On four CPUs it only ate one CPU, which no test noticed.
   - gpio and pl061 had the same loop (copied), and so does edu (not this branch's, the same fix).
   - Fix: `taaj::sleep_forever()`, a minute at a time, used by all four, and `taaj::sleep`'s doc now says the bound.
6. **The platform self-test failed on RISC-V** (`no kernel's line found to ask for`): the PLIC has no line of the kernel's, so KernelLine cannot be asked there. It is now skipped and said (`no line is the kernel's here`) where no line is the kernel's; anywhere else a missing one still fails. riscv64-test's init boot now checks the self-test line, and fails on its FAILED, which the test had let pass.
7. **The AArch64 kernel did not build**: platform_devices.rs called `gic::has_shared`, private to the gic module. `arch::shared_line_exists` now says it.
8. **power refused the fake SSDT's controllers above 4 GiB**: acpi_pins took only Memory32Fixed ranges. A QWord memory range (`Resource::Address`, kind memory, no translation) is now a range too. A range with a translation is still refused, and a test checks both.
9. **The PC's GSI 2 was not tested** (a hand mutant removing it survived). The test now also checks a machine with no override, where GSI 2 must still be the kernel's.

## Bugs found by review (in the bases)

From the review of k76-devmgr-2 and k220-k245-1 (the coordinator's mail). Each is its own commit with its test; which tests were seen failing before their fix is said after the list:

1. **usbstorage served the read-only disk.look.in as the writable disk with `kind usb 3`** (k76-devmgr-2). It counted its handles from `controllers::MOST` and not from the device table's USB places. Fixed in 7140fc4f1 with `devices::usbstorage::{OTHERS_AT, DISK_HANDLE, disk_handle}`, plus a test of the place for every count.
2. **A controller with more than 50 root ports** had its 51st port named as the next controller's first. A stick with no serial number could then be taken for another (k76-devmgr-2). Such a controller is now refused (3b97ebb71), with a test and a compile-time check of the spacing.
3. **A closed end stayed named in init's table** (k76-devmgr-2). When a card or controller was missing, the freed number went to whoever was granted the place, and that number could by then be another object. Two related faults: `$n` was replaced inside longer names (`$nic`), and a plain service file could say `place`. Fixed in 1b579ca3a:
   - `close_end` returns the pair with the closed end 0, `#[must_use]`, and init denies unused results;
   - `$n` and `$.n` are replaced only where a name's part ends;
   - `place` is refused outside a file of places;
   - servicefile tests cover the last two.
4. **Stale docs** (k76-devmgr-2): ports 50 apart, usb.service as one file of places, power.profile as handle 9 (d9c3ff2ba).
5. **A resume that could never succeed held every other user's hibernation off**, and power then cut their session (k220-k245-1). Fixed in 42d13e65c:
   - such an image is put aside as `/var/hibernate.failed`: its ring's key does not open it, its length or a page's seal is wrong, its kernel words fail, the CPUs differ, or the kernel refuses it for a reason other than a timeout;
   - one that may yet succeed stays where it is;
   - `devices::hibernate::NotResumed` with a host test;
   - hibernate-user64's boots 5 and 6: bob hibernates on one CPU, his resume on two is refused and put aside, and ann's press then writes her own image.
6. **An administrator whose `/var/session` could not be written went on, and hibernate sealed their session with the system ring**, which anyone's log-in resumes (k220-k245-1). Fixed in 3464a5326: `keyring::Ring::system_hibernate_key` refuses while any user's ring is unlocked, keyd's Hibernate uses it, and hibernate and the log-in say why. A test covers it.
7. **Intel's `fired()` read bit 24 of a group as a pin** (24 pads a group, fewer in a community's last) and never switched it off. PADBAR and the group registers were not checked against the community's `_CRS` length, and the firmware's paths were said with their control bytes (k220-k245-1). Fixed in 1d981d161:
   - `fired` masks to the group's pads and switches off a stray enable;
   - `Intel::new` takes the range's length and checks every register inside it;
   - `acpi_pins::shown` replaces control bytes, and `Granted::decode` refuses them;
   - two hid tests and a devices test cover it.

Each fix's test was run against the code before it, and failed there, for bugs 1, 2, 3 and 7. Bug 4 is docs. For bug 6, the test is of the new `system_hibernate_key`, and a hand mutant without its check was caught. Bug 5's boots were not run on the code before the fix. They need the line the fix adds (`put aside as /var/hibernate.failed`). The old code refused ann's press with `holds bob's session` (k220-k245-1's boot 3 shows that refusal), and the boot fails on it.

## Tests

- **Host:**
  - kernel64 lib: 775 pass, platform_check's 6 among them (every range rule, every line rule, the GIC's private lines, the PC's ISA lines where the MADT routes them).
  - devices: 187, including acpi_pins on `ssdt-platform.aml` (whole pages asked, the QWord range, a range with a translation refused, control bytes) the review's usbstorage and hibernate tests, and `passed_from_watch`.
  - hid: 39. servicefile: 58 + 5. keyring: 39. usb: 147.
- **Hand mutants, 28.** Each was applied alone, its crate's tests run under the 3 GB cap, and the file restored. All 28 were caught:
  - platform_check, 16: each of the 8 range rules emptied, Unaligned's `||`, size 0, NoSuchLine, KernelLine, LineHeld for a granted line and for a held one, the GIC's private bound, GSI 2. GSI 2 survived the first round: bug 9, now caught.
  - devices.table's DMA-0 rule for dt rows.
  - `platform_ask`'s rounding.
  - Intel's group mask and PADBAR bound.
  - servicefile's whole-token `$n` and `place` refusal.
  - `system_hibernate_key`.
  - the 50-port refusal.
  - usbstorage's disk handle.
  - `Granted::decode`'s control bytes.
  - the QWord translation check.
  - an empty WATCH path.
- **A driver asking without the handle:** pl061's own device handle asking for another node is refused (`AccessDenied`), said at every virt boot. A PLATFORM ask on any device handle is AccessDenied in the kernel (device.rs); only `Object::Platform` reaches `platform_devices::call`.
- **Boots** (KVM where the host has it; this worktree, one `make` test at a time, on the branch as committed). The host was shared with many other boots all night:
  - `aarch64-test`: all passed, the new `pl061` job among them. Its lines:
    - the self-test's 13 refusals;
    - `node 1 (arm,pl061) granted to init (48): 0x9030000-0x9030fff, line 39 (level, active high)`;
    - pl061's refused ask and `PrimeCell 0xb105f00d`;
    - `waiting on line 39`, and, after QMP's system_powerdown, `pin 3 fired (QEMU virt's power button)`.
    - A first run had smp20 and clockless not finish within 20 s, with `CPU 0 had no tick for 340 ms` (the host); the rerun passed whole.
  - `platform64-test`: passed. Its first runs found Bugs 3 and 4.
  - `riscv64-test`: all passed, with `[selftest] platform: 12 refusals, each for its reason (3 stand-ins for what this machine lacks; no line is the kernel's here)`. Its first run passed while the self-test said FAILED: Bugs, 6, and the check that now catches it.
  - `hibernate-user64-test`: all six boots passed, among them the two new ones for the review's bug 5. The first run stalled at boot 1 on the spinning i2chid (Bugs, 5: one CPU).
  - `thermal64-test`: all nine boots passed. Boot 9 has GPO1 and I2CA granted, GPO0 refused (`a PCI BAR or a PCI host's window`: Intel's pages overlap QEMU's), gpio setting pin 0x9, and i2chid's `not a DesignWare I2C controller`.
  - `devmgr64-test`, `usbmany64-test`, `quickboot64-test`: passed.
  - `boot64-test`: passed. A first run failed in smp64's one-CPU boot on the spinning i2chid (Bugs, 5). The rerun after that fix failed at two CPUs on `CPU 0 had no tick for 1960 ms` (the host stopped the guest; logd's one-second check tripped). The third run passed whole.

## Not done

- **Real hardware.** Neither a laptop's GPIO controller nor an AMD I2C controller has been driven. On a laptop, read power's `ACPI-only:` lines (granted, or the kernel's refusal) and gpio's `pin ... set` first.
- **gpio and i2chid start on every ACPI PC** (`when acpi`) and wait, idle, where power was granted nothing. A fact for "power was granted a controller" would need power to tell init; not made.
- **More than a node's first range and first line**, and nodes without `reg` (gpio-keys itself), are not described. No board here needs them yet.
- **DMA for a platform device**: none is given. A device-tree device that DMAs (an SoC's own Ethernet, say) needs the IOMMU's stream ID from the tree: K221's lane.
- **Intel's other pad layouts** and **Intel's ACPI-only I2C controllers**: as k220-k245-1 left them.
- **init's table keeps numbers for net.in and disk.in** when net does not run or a disk driver is given up. Both are granted to nobody after that, so nothing is handed a stale number; making them 0 too is left.

## Testing note

- **Reviewed:** each commit's staged diff, before committing. The bases were read again for the seven review findings above, the kernel half against MaK-WSL's rules (mail 589) one by one. The boots' logs were read line by line for the new paths, not only for the tests' greps.
- **Host:** `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`; `cargo test --release` in devices, hid, servicefile, keyring and usb.
- **Boots:**
  - `make platform64-test`: QEMU with a fake SSDT whose controllers are at 4 GiB, on a pc-dimm that is not in the E820 map.
    - GPF0 (AMD GPIO, GSI 5 edge) and I2CF (AMD I2C, GSI 3) are granted.
    - GPF1 is refused: another platform device's pages.
    - GPK0 is refused: the IOAPIC's frame.
    - GPR0 is refused: the kernel's own pages.
    - power says `platform devices: asked - 2 told`; gpio sets pin 0x9 and waits on its line; i2chid finds no working controller at I2CF (nothing is there) and says so.
  - `make aarch64-test`, job `pl061`: the lines of the virt boot above, the power button pressed over QMP.
  - `make hibernate-user64-test`, boots 5 and 6 (the review's bug 5): bob's image made on one CPU is put aside on two (`can never be resumed: put aside as /var/hibernate.failed`), and ann's press then seals her own image.
  - `make thermal64-test`, boot 9: power's lines now end in the kernel's answer.
  - `make devmgr64-test`, `make usbmany64-test`, `make boot64-test`, `make quickboot64-test`, `make riscv64-test`: as before, with the platform self-test line.
- **By hand:** on QEMU virt (`make run-aarch64`), `system_powerdown` in the monitor: `[pl061] pin 3 fired (QEMU virt's power button)`.
