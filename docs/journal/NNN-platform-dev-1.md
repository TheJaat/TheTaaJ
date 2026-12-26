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
- power asks for every ACPI-only controller `devices::acpi_pins` finds (`platform_ask`: the ranges' union, rounded out to whole pages, and the GSI with its trigger and polarity), says what the kernel answered on its `ACPI-only:` line, and tells drivers what it was granted: `abi::power::PLATFORM_DEVICES` (17), asked by gpio on `platform.gpio` and by i2chid on `platform.i2c` and passed on by init with the asker (never power.watch: Bugs found by review, 4). Each granted controller comes as one `PlatformDevice` message (power.idl) with its device handle, then the channel is closed.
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

## Bugs found by review (this branch's)

The coordinator's security review of this branch (the device-tree path was found sound: no DMA for Fixed, exclusive lines, the deadlock fix). Each fix's host test was seen failing on the code before it (fixes 1-4), and the x86 ones are in the boot's self-test too (`20 refusals` on platform64). An independent review of the fixes found four more, fixed after it (marked "second review").

1. **A high-bit alias mapped any memory** (critical). check() had no upper bound, and x86's `leaf_entry` wrote `phys | flags` unmasked, so a PLATFORM_ACPI ask at `(1 << 52) | page` passed every rule and mapped the kernel's own page (the CPU ignores bit 52 there). Fixed:
   - `Facts::address_limit` and Refusal::BeyondAddress. On a PC it is `x86_address_limit`: CPUID 0x8000_0008's MAXPHYADDR (52 at most), less SME/SEV's C-bit and reduction (CPUID 0x8000_001F) and TME-MK's key-id bits (IA32_TME_ACTIVATE, read only where CPUID says TME). A tree's machine uses what its entries hold.
   - paging.rs's `leaf_address` masks the address with each format's mask, with a debug_assert, in every format's leaf: x86 bits 12-51, AArch64 12-47, RISC-V's 44-bit page number, LoongArch 12-47.
   - Tests: `an_address_past_the_machines_is_refused_whatever_its_low_bits_name`, `a_pcs_address_limit_is_maxphyaddr_less_encryption_and_key_ids`, `a_leaf_never_holds_a_bit_past_its_address`; the self-test asks for `limit | kernel page` and `limit`.
   - Other callers that map a physical address for a program were read: a PCI BAR's base is the kernel's own enumeration (CONFIG_WRITE windows start past the BARs), mmio_devices' and the serial port's come from the tree, the framebuffer from the loader. None takes an address from a program.
2. **The PC's deny list missed the firmware's and the kernel's** (high). It is now an allow-list on the PC: only the map's holes and what it calls reserved (Refusal::FirmwareMemory for the rest: ACPI's, the loader's, bad memory), less:
   - UEFI's runtime regions (Refusal::FirmwareRuntime);
   - from ACPI's tables (`note_pc`): MCFG's ECAM windows, the HPET, VT-d's units (64 KiB each), AMD-Vi's (512 KiB), WDAT's memory registers;
   - the console's framebuffer;
   - the LAPIC and IOAPICs, as before.
   - Test: `on_ovmfs_pc_only_reserved_memory_and_the_maps_holes_are_given`, a PC laid out as OVMF's, each refusal and three grants; `the_firmwares_tables_name_their_devices` for the parsers.
   - Second review: a list cut short fails closed - the BIOS loader keeps 64 E820 entries and the kernel 64 runtime regions; at that count every ask is refused (`note_cut`) and the self-test says why it did not run. The self-test's FirmwareMemory page is one no other fact covers, and the locality-4 case is left out where runtime regions cover it.
3. **Only the TPM's locality 0 was refused** (medium). `pc_tpm`: the whole TPM place (0xFED40000-0xFED45000) always, and a CRB TPM's control area from TPM2. The host test's world now has what tpm.rs notes (locality 0's page), which had hidden it; `every_tpm_locality_and_a_crb_area_are_refused_with_or_without_tpm2`.
4. **Anyone holding power.watch got the platform devices** (high: the shell holds it). power answered PLATFORM_DEVICES on power.watch with every device. Fixed:
   - power.watch passes WATCH and I2C_HID only.
   - gpio and i2chid ask on their own channels, `platform.gpio` and `platform.i2c`, granted by their service files alone and never in the registry (handles `devices::power::GPIO_PLATFORM_HANDLE` 1, `I2CHID_PLATFORM_HANDLE` 3). No registry number is used.
   - init writes the asker from the channel (PlatformDevices grew `asker`, idl/power.idl), and power tells each its own kind: GPIO controllers to gpio, AMD's I2C ones to i2chid.
   - Tests: devices' `init_passes_power_watchs_requests_to_power` (now refusing it), `the_platform_devices_go_to_their_own_drivers_alone`, the handles' places; servicefile: `platform` only power's, `platform.gpio.out` only gpio's, `platform.i2c.out` only i2chid's, the shell none, no name in the registry (seen failing with the shell granted one).
   - Boot: platform64 types `powerwatch platform` at the shell: `powerwatch: platform devices refused`.
5. **The weaker ones:**
   - power closes its platform handle once every controller is asked.
   - At most 64 grants and 64 MiB in all (Refusal::TooMany).
   - The PC's SCI (the FADT's, through the MADT's routes) and the RTC's IRQ 8 are always the kernel's, wired or not.
   - RISC-V lines are bounded by the PLIC's (or APLIC's) sources.
   - A tree's node whose pages take in another node's registers is refused (Refusal::SharedPage); always, not only for different holders.
   - gpio: a WATCH only of a pin power named for a driven controller ("*" stays, and only i2chid may use gpio.pins: a servicefile test); 32 watchers, 4 a pin; a watcher with a closed end forgotten when its pin fires (second review: under the list's lock, so no thread closes a reused number); AMD's register span and Intel's ranges checked against BAR 0's size (`registers_fit`). AMD's configure already took power's pins only.
   - Second review: efi.rs's `regions()` had been put between `init`'s comment and `init`.
6. **The self-test said FAILED on every PC boot after these fixes** (platform64's first run: `0xfd000000 ... gave Err(PciBar), not KernelDevice`; the other PC tests passed, as they do not read the line). The framebuffer, now the first device the kernel keeps, is the display's BAR too, so its page is refused as a BAR first. The self-test now takes, for each kind, the first of its ranges refused for that reason, or a stand-in where none is (`20 refusals, each for its reason (6 stand-ins ...)`).

**Mutants for these fixes, 36**, applied alone in a separate worktree, each crate's tests run under the 3 GB cap. All are caught but one run of one, by design (below):
- fix 1: no bound, the bound a page late, SME's reduction, the C-bit, TME's key-id bits, the 52-bit cap, RISC-V's mask widened, the leaf unmasked - run twice: in a debug build the test passes, as the debug_assert (which the mutant leaves) still stops the leaf; in a release build the test catches the missing mask;
- fix 2: the map check gone, reserved inverted, the runtime rule gone, MCFG's first bus, the HPET in I/O space;
- fix 3: no TPM place, no CRB area, the place one page long;
- the weaker kernel ones: both caps by one, IRQ 8, the SCI, SharedPage;
- fix 4: power.watch passing it, any handle count, an unknown asker, the old one-byte form, the program's asker kept, gpio told an I2C controller, i2chid told a GPIO one, the shell granted platform.i2c.out, another service granted `platform`;
- gpio: AMD's span, Intel's ranges, any pin watched, both watcher caps.

## Bugs found by review (the third review)

The coordinator's third review of 8a9934e4..dc1e2e59 and cd5ec292c, ac48a11c8 found the asker byte, the per-asker filtering, the address limit, the caps, the fail-closed lists and no TOCTOU sound. It also corrected this journal: BARs the kernel enumerates are refused, and the bus scan covers every bus (Not done had said otherwise). What it asked for, each with its test (the mutants below show each test catches its rule):

1. **A seal.** PLATFORM with `PLATFORM_SEAL` (`u64::MAX - 1`, no new op number) seals every platform handle: a key not granted before is refused (`refused - sealed`), and one granted before still gives the same device, so a power started again gets what it had. power seals after its asks, then lets its copy go; init seals on a machine whose firmware is not ACPI's, once everything has started. `once_sealed_only_what_was_granted_is_found_again`; platform64: `sealed by power (N): 2 platform device(s) granted`.
2. **Refused, never masked.** `leaf_entry` and `map` return `MapError::BeyondAddress` for an address with a bit past the format's, or past the machine's limit (set at boot from MAXPHYADDR, less encryption's bits), in debug and release builds. `map` checks before making a table, and `split` before taking a frame. `try_map_mmio` refuses; WDAT, VT-d, AMD-Vi, netdebug, the last-words framebuffer and virtio-mmio go on without the device; `map_mmio` stops for the kernel's own devices. At enumeration, a BAR in usable memory or past the limit is not believed, and is said (`pci::bar_lie`). Tests: `a_leaf_never_holds_a_bit_past_its_address`, `a_page_past_the_machines_addresses_is_refused`, `a_bar_in_usable_memory_or_past_the_machine_is_not_believed`.
3. **A CRB TPM's buffers.** The control area's command (0x18, 0x1C) and response (0x24, 0x28) buffers are the TPM's. `a_crb_tpms_buffers_and_a_whole_mcfg_are_read`; platform_check's PC world has one.
4. **gpio's dead watchers.** On WATCH, watchers whose end is closed are taken out and closed before the caps are counted. `watchers_that_went_away_do_not_use_up_the_caps`.
5. **init's busy loop.** power.watch and `platform.gpio`/`platform.i2c` were received into 8 bytes; a longer message stayed queued and woke init for good. Now MESSAGE_MAX bytes. platform64's `powerwatch platform` sends 64 bytes first and checks that init closed both (`refused, both closed`).
6. **The PC's place.** Only 0xFEC00000 to 4 GiB is given (Refusal::Placement, checked after the other range rules so they are said first). That takes in everything below TOLUD or TOM and above 4 GiB, so those registers are not read. Also refused: every ACPI table's pages, from the RSDP and the root to the DSDT and the FACS (Refusal::AcpiTable); the SRAT's memory; bridges' windows; expansion ROMs. power asks no wider than its `_CRS` pages. The fake controllers moved to 0xFEF00000, and GPH0 in the PCI hole is refused. Tests: `every_tables_place_is_known_and_an_unreadable_one_is_said`, `an_expansion_rom_is_found_where_the_firmware_placed_it`, `a_bridges_open_windows_are_its_memory_and_prefetchable_ones`, acpi_pins' gap tests.
7. **The loaders' kinds** (bootloader). Persistent memory (E820 7, 12, EfiPersistentMemory), unaccepted memory, soft-reserved memory (E820 0xEFFFFFFF, EFI_MEMORY_SP) and the firmware's own (EfiReservedMemoryType) each get a kind (7-10). The kernel never uses them as RAM and refuses them to platform asks. `MemoryMapFlags` at 240 says whether the kinds are given, the map was cut, or the runtime regions were. A kernel booted by a loader without the flags refuses every platform ask on a PC, as it does for a cut map. Tests: bootloader `memkind_test.c` and `longmode_test.c`; kernel `a_pcs_map_is_trusted_only_whole_and_with_its_kinds`.
8. **Fail closed on tables.** If an MCFG, HPET, DMAR, IVRS, WDAT, TPM2, SRAT or FADT is present but cannot be read or parsed, every ask is refused, and the self-test says why. The same holds for a CRB control area that cannot be read, or a table whose length cannot be.

The self-test now tests 22 refusals on a PC.

**An independent review of these fixes** (read only) found nothing that would stop a QEMU boot. It found these, each fixed with its test:

9. **The CRB control area was read through the cached direct map.** That map covers all of 0-4 GiB on a PC, so every MMIO control area was read cached and a byte at a time. It is now always mapped uncached and read 32 bits at a time, as Linux's tpm_crb does. One in usable memory is not read, and every ask is refused.
10. **AMD's encryption took address bits wherever CPUID said it could be on.** An SME-capable CPU with SME off kept 43 of its 48 bits, and that limit now guards every page-table leaf and every BAR. Now the bits are taken only if SYSCFG's bit 23 (SME on; read only on a machine of its own) or SEV_STATUS's bit 0 (a SEV guest) is set. Test: `amds_encryption_takes_bits_only_where_it_is_on`.
11. **A WDAT the watchdog cannot use refused every ask**: one switched off, with odd times, or with actions missing (common on Intel boards with a BIOS watchdog option). The registers' pages now come from the entries alone (`Wdat::memory_pages`). Only a table whose entries cannot be read whole fails closed. Test: `every_memory_register_is_found_even_in_a_table_not_used`.
12. **Tables that failed open**:
    - A SRAT with an entry cut short silently lost the memory after it. It is now `Srat::cut`, and every ask is refused.
    - An HPET too short to say anything was skipped. Now every ask is refused. One in I/O space still has no range.
    - A listed table whose signature cannot be read was already covered: `table_ranges` reads every listed table's header and fails closed.
13. **The seal on a PC depended on power reaching it.** init now seals at the end of the boot unless the firmware is ACPI's and a service holding the handle is running. It also seals when that service is given up on.

The review's nits, left as they are:
- ROM sizing turns a bridge's decoding off for a moment, as Linux does.
- A BAR is checked against usable memory only, not the loader's or ACPI's memory, which a map cut short would also miss (every platform ask is refused then).
- The paging test sets the global limit to 1 TiB while other tests run (no test maps that high).

**Mutants for items 1-8 and the review's fixes**: 50 distinct hand mutants, each applied alone in a separate worktree, with its crate's tests run under the 3 GB cap (the bootloader's under `make -C tests`). All 50 are caught. Five survived their first run, and tests were added for each:
- split taking a frame first;
- `holds` ignoring the limit;
- a bridge's ROM BAR read at 0x30;
- the placement rule by overlap;
- a SRAT shorter than its header, cut where an entry ends.

They cover:
- **the seal**: ignored; refusing the granted.
- **refuse, not mask**:
  - the format's bits, in debug and release builds;
  - the limit: none, a page early, ignoring size;
  - map making tables first; split; `holds`;
  - BARs past the limit or in memory believed;
  - the ROM: the bridge's offset, not put back, decoding left on;
  - bridge windows: the upper half, a closed window kept.
- **CRB**: no response buffer; the size taken from the command buffer's; no high half; FIFO given a control area.
- **gpio**: dead watchers kept.
- **placement**:
  - none; by overlap; from 0xFE000000;
  - no ACPI-table rule; no root; no FACS;
  - power's hull over a gap.
- **the loaders' kinds**:
  - each `map_doubt` case;
  - E820 12; soft-reserved; the cut flag;
  - UEFI's SP, persistent and firmware kinds.
- **fail closed**: a partial MCFG; an unreadable table skipped.
- **the review's fixes**:
  - SME, SEV;
  - WDAT's non-memory registers, its 8-byte default, a short WDAT;
  - the SRAT's cut, both ways;
  - a short HPET.

## Bugs found by review (the fifth review)

The coordinator's fifth review of fb46ff59, 8cc283d and f2f7671be confirmed these: the seal's lock; a restarted power limited to its grants; the boot info read by Size; the MAXPHYADDR refusal; the MSR reads (safe on Intel); the fail-closed tables. It found two real problems, each fixed with a test or a boot check:

1. **The PC's place gave chipset registers nothing refused.** The place was 0xFEC00000 to 4 GiB, less whatever was refused. That gave:
   - AMD's SPI (0xFEC10000) and eSPI (0xFEC20000) controllers, which program the flash;
   - AMD's AcpiMmio (0xFED80000-0xFED81FFF: PM, SMI, the watchdog);
   - Intel's MCHBAR, DMIBAR and EPBAR (0xFED10000-0xFED1BFFF), RCBA (0xFED1C000-0xFED1FFFF) and TXT (0xFED20000-0xFED3FFFF);
   - the flash's window (0xFF000000 to 4 GiB);
   - all of the LAPIC's megabyte but its page.

   Now:
   - `PC_PLACES` is an allowlist: only AMD's FCH I2C controllers, a page each from 0xFEDC2000. The last page, 0xFEDC6000, is I2C or UART0, depending on the family. Since the sixth review this applies on an AMD or Hygon PC only.
   - Refusal::ChipsetWindow is a backstop by name, checked before the place. It covers the seven windows above and, where an Intel host bridge or LPC bridge says them, MCHBAR (00:00.0, 0x48), DMIBAR (0x68), EPBAR (0x40) and RCBA (00:1F.0, 0xF0), wherever firmware put them.
   - Tests: `on_ovmfs_pc_...` (each named window refused as such, the rest of 0xFEC00000-4 GiB outside the place, AMD's I2C pages given) and `intels_chipset_says_where_its_own_registers_are`.
   - The self-test now has 23 refusals on a PC: its free page is in the place, and its stand-ins are in a free stretch anywhere.
   - platform64's fake controllers moved to 0xFEDC4000 and 0xFEDC6000.
   - **AMD's GPIO is no longer given on any PC.** Its bank 0 (0xFED81500) is not page-aligned and shares AcpiMmio's page, so no grant can leave PM, SMI and the watchdog out. thermal64's GPO1 is refused there now, as a chipset register.
2. **The seal failed open when power ran but never reached its asks** (AML that does not load, or a start that failed before it). init saw power hold the handle and did not seal it either. Now:
   - power takes the handle at the top of its start into a guard that seals and closes it on every path out: an early error, a PSCI or SBI machine, AML that does not load, and after the asks.
   - init seals (`seal_for`) wherever the holder will not: it could not be started or started again, it kept ending, or it was stopped.
   - Sealing early harms nothing: init asks for a tree's nodes before power starts.

The review's hardening, done:
- **Stage 2's E820 loop**: stops at its page's 128 entries, and says the map was cut (MultiBoot.Flags bit 31, then TAAJ_MAP_CUT). An entry that ACPI 3.0 says to ignore is kept as reserved, never dropped into a hole. Test: longmode_test's cut flag.
- **The FADT's tables**: DSDT and X_DSDT, FACS and X_FACS, all four refused (`acpi::fadt_tables`).
- **TPM2**: every TPM2 table's CRB area and buffers, not only the first's.
- **MCFG**: an entry whose last bus is below its first fails closed.
- **Kept functions**: the kernel's own (its IOMMU, netdebug's card) have their ROMs and bridge windows noted too. Their BARs already were.
- **The boot info's room**: the UEFI loader checks at compile time that 256 bytes hold TaajBootInfo_t.
- **The paging test's limit** is its own thread's, so it never changes what a test beside it maps.

**Mutants for the fifth review**: 19, all caught:
- each of the seven chipset windows removed;
- the ChipsetWindow rule removed;
- the place widened back to 0xFEC00000-4 GiB, or a page short;
- `intel_chipset`: any vendor read; MCHBAR's or RCBA's enable bit ignored; MCHBAR's upper half dropped; DMIBAR too small;
- a backwards MCFG entry read;
- X_DSDT or X_FACS dropped;
- the stage-2 cut flag ignored.

**Bugs found by the boots of the fifth review's fixes**:
- platform64 expected the self-test's 22 refusals; there are 23 now, with ChipsetWindow.
- iommu64-amd's self-test said FAILED: "no free page below 2^39, where platform devices are". QEMU's AMD-Vi is kept at 0xFED80000, 512 KiB, which takes in all of AMD's I2C window, the only place given. Where every page of the place is some fact's, the self-test's free page is now a stand-in place in its free stretch. The page it checks outside the place is never in that stretch.

**Tests that do not fail first** (no host test can reach them):
- the power guard and init's `seal_for`: power and init are programs, not host-tested. The boots show the guard: platform64's `sealed by power` after the asks, and the virt and RISC-V boots' `sealed by power` at its start. The path where AML does not load has no boot.
- the stage-2 bound and the ACPI 3.0 entry: assembly.
- the kept functions' ROMs: wiring.
- the paging limit: a test-only change.

**Boots after the fifth review's fixes** (this worktree, one test at a time, the kernel at 1eab5f41 and then at 4f799854, the bootloader at 6480d88). All passed in the end, and no log has the self-test's FAILED:
- platform64: 23 refusals. GPF0 (0xFEDC4000) and I2CF (0xFEDC6000) are granted, GPH0 is outside the windows, and the handles are sealed by power. It failed once first, expecting 22.
- thermal64: GPO1's page (0xFED81000) is refused as a chipset's own registers, and I2CA (0xFEDC2000) is granted.
- boot64 (BIOS), boot64-uefi, quickboot64, tpm64, iommu64: 23 refusals.
- iommu64-amd: failed first (see above), then passed with 23 refusals and 6 stand-ins after the fix.
- aarch64: 20 refusals, sealed by power, then by init.
- riscv64.
- Host: kernel64 795 pass, 3 ignored; devices 192; servicefile 58+5; bootloader 545.

## The sixth review

The sixth review of 4f799854, 6480d88 and 452beae1d found no real bugs. It confirmed:
- the Intel config reads (offsets, masks, enable bits);
- the E820 bound;
- that the self-test cannot widen a grant;
- that ChipsetWindow is checked before Placement.

Its small final round:
1. **`PC_PLACES` only on an AMD or Hygon PC** (`rules::amd_host`). The host bridge's (00:00.0) vendor must be 0x1022 or 0x1D94, or the CPUID vendor AuthenticAMD or HygonGenuine. On an Intel PC the place is empty and every ask is outside it. QEMU's host bridge is Intel's, and under KVM the CPU's vendor is the host's. The first platform64 boot after this change therefore refused GPF0 and I2CF as outside the windows on this Intel machine. That shows the gate is wired, but the test failed. Now platform-test, and thermal-test's touchpad boot (9), run on `-cpu ${TAAJ_CPU:-qemu64},vendor=AuthenticAMD`. platform-test also boots a second time with vendor=GenuineIntel: GPF0 and I2CF are refused as outside the windows, nothing is granted, and the self-test passes. Tests: `only_an_amd_or_hygon_host_has_the_fchs_windows`, and platform64's Intel boot.
2. **A PSP-shared bus is never asked for, whichever of its ids says so.** AMDI0019 is the DesignWare bus AMD's PSP drives too, where a PMIC or a VRM can sit. It was already refused when it came first. Now a device with AMDI0019 anywhere among its `_HID` and `_CID`s is PspI2c, even after an AMDI0010. The FCH's own I2C ids are still asked for: AMDI0010, AMD0010 and AMDI0510, all plain DesignWare I2C in Linux's list. No UART id is taken: no driver here wants one. Test: `a_bus_the_psp_shares_is_never_asked_for_whichever_id_says_it`.
3. **0xFEDC6000 is labelled** "I2C or UART0, depending on the family".
4. **init seals at a deadline.** Where power holds the platform handle at the end of the boot, init seals it 30 seconds later (`PLATFORM_SEAL_DEADLINE_SECONDS`), from its supervising loop: `seal_at` is a wake time like the watchdog's and the restarts'. This covers power hung in AML, which neither seals nor ends. A second seal changes nothing, and the kernel prints nothing for it, so the kernel's "sealed by init" means power was late. The deadline was first a thread of its own. boot64 caught that: the thread ended 30 seconds after the boot, so the first `ps` showed 40 threads and the last 39.

**Mutants for items 1-2**: 8, all caught:
- `amd_host`: any bridge taken; Hygon's bridge dropped; the device id read as the vendor; AMD's or Hygon's CPU dropped;
- acpi_pins: the PSP check removed; the PSP check on the `_HID` only; PspI2c asked for.

**Not reached by a host test**: the `amd_host` wiring in `gather` (platform64's Intel boot covers it), and init's deadline. The deadline is not booted: no boot has power hang in its AML.

**What these choices cost, knowingly:**
- **Sealing early on power's first failure loses ACPI-only I2C until reboot.** A power that fails or is given up on seals through its guard or through init, and a power started again cannot ask any more. This fails closed: a touchpad on AMD's I2C stays off until the next boot.
- **Stale X_ pointers refuse everything.** All four FADT pointers (DSDT, X_DSDT, FACS, X_FACS) are refused. If firmware leaves a stale X_ pointer at memory that is not a table, that memory is refused too. If any of them cannot be read, every ask is refused (fails closed).
- **MCHBAR, DMIBAR, EPBAR and RCBA are read once, at boot.** Firmware does not move them after boot; anything that did would not be seen.
- **AMD's GPIO is refused**, so an i2c-hid device whose interrupt is an AMD GPIO pin polls instead.

**Boots after the sixth review's round** (this worktree, one at a time, the kernel at 0e533e23, the bootloader at 6480d88). All passed, and no log has the self-test's FAILED:
- platform64: on the AMD-vendor boot, 23 refusals, GPF0 and I2CF granted, sealed by power; on the Intel boot, both refused as outside the windows, nothing granted, the self-test passing with 7 stand-ins.
- thermal64: I2CA granted, GPO1's page refused as a chipset's own registers.
- iommu64-amd, boot64, quickboot64: 23 refusals.
- Failures on the way, each fixed and booted again:
  - platform64's first boot after the vendor gate: KVM's CPU is the host's (Intel), so the AMD window was refused.
  - boot64 caught the deadline's thread, which ended under the `ps` check.
- One more boot64 failure, not reproduced: a stall in the threads self-test (`IrqClock::take` under `schedule_as`), while another lane's KVM boots were running. This round changed nothing in the scheduler or irqtime. The next boot64 got past the threads self-test, and a third passed.
- Host: kernel64 796 pass, 3 ignored; devices 193.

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

**Boots after the security fixes** (the tips as committed, this worktree, one test at a time): `platform64-test` (`20 refusals, each for its reason (6 stand-ins ...)`, `asked by gpio - 1 told`, `asked by i2chid - 1 told`, `powerwatch: platform devices refused`), `aarch64-test` (18 refusals on virt, the pl061 job), `riscv64-test` (17), `hibernate-user64-test`, `thermal64-test`, `devmgr64-test`, `iommu64-test`, `iommu64-amd-test`, `tpm64-test`, `boot64-test`, `quickboot64-test`: all passed, and no log of them has the self-test's FAILED. riscv64-test's first run failed only on its own expected line (the self-test now also says `no firmware map here`); the script was fixed and the rerun passed.

**Boots after the third review's fixes and their review** (the tips as committed, this worktree, one test at a time). All passed, and no log has the self-test's FAILED or `not run`:
- `platform64-test`:
  - `22 refusals, each for its reason (6 stand-ins ...)` on the BIOS loader;
  - GPF0 and I2CF granted at 0xfef00000 and 0xfef02000;
  - GPF1, GPR0 and GPK0 refused, and GPH0 refused as `outside where this machine's platform devices are`;
  - `sealed by power (79): 2 platform device(s) granted`;
  - `powerwatch: platform devices refused, both closed`.
- The loader's two paths:
  - `boot64-uefi-test` (`TheTaaJBoot (UEFI)`, 22 refusals, 5 stand-ins);
  - `boot64-test` and `tpm64-test` (`TheTaaJBoot (BIOS)`);
  - `quickboot64-test` and `iommu64-test` (UEFI).
  - On both paths the map's kinds come through, so the self-test runs and nothing is cut.
- `iommu64-test` and `iommu64-amd-test`: DMAR and IVRS read, the self-test run.
- `devmgr64-test`, `hibernate-user64-test`.
- `aarch64-test`: 19 refusals; `sealed by init (48): 1 platform device(s) granted`; the pl061 job.
- `riscv64-test`: 18 refusals; sealed by init.
- `thermal64-test`: its first run failed on boot 9's own expected line. Intel's GPO0 is no longer asked for (its communities leave 0xfdad0000 between them), and power said `not one a driver here drives`. power now gives the reason (`its memory ranges leave pages between them, which one grant would give too - not asked`), the script expects it, and the rerun passed with GPO1 and I2CA granted.
- A one-off boot with a CRB TPM (`-device tpm-crb` over swtpm; there is no make target for it): the control area is read, and the self-test runs with its 22 refusals (`[tpm] TPM2 table: a TPM with the CRB interface (not driven yet)`).
- `make unsafe-check`'s lint on the kernel (`cargo clippy` with `undocumented_unsafe_blocks`): clean.

## Not done

- **Intel's GPIO communities on a PC are not given.** They sit at P2SB's SBREG (0xFD000000 on many boards), below the PC's place. SBREG is P2SB's BAR 0, and P2SB is usually hidden: reading it means unhiding the device, which cannot be tried on QEMU. A visible P2SB's BAR is refused as a PCI BAR anyway. Giving the GPIO communities' port ids alone needs SBREG known and the community table per chipset; until then an Intel laptop's GPIO and its touchpad's pin wait (i2chid polls).
- **One grant per `_CRS` range.** A controller whose ranges leave a page between them is not asked for at all: one grant of their hull would give that page too, and a device handle has one range. Intel's three communities are such a controller.
- **SR-IOV's VF BARs** are not refused by name: the kernel reads no configuration space past byte 255, where the SR-IOV capability is. They lie in a bridge's window or a host's, which are refused; outside those they would be below 4 GiB only inside the place, where no PC puts them.
- **Windows of PCI segments other than 0**: MCFG's ECAM of every segment is refused; their memory windows are known only from `_CRS` of their host bridges, which the kernel does not read. On a PC they are outside the place.
- **AMD's GPIO controllers on a PC are not given** (the fifth review): their banks share AcpiMmio's page. A board whose GPIO had a page of its own would need its window added to `PC_PLACES`.
- **AMD's UARTs and Intel's ACPI-only LPSS controllers are not in `PC_PLACES`**: no driver here wants them. Intel's LPSS I2C controllers are PCI functions and are handed out as such.
- **A SharedPage rule on AMD's FCH** (item 9 of the third review; moot now that AMD's GPIO page is refused): GPIO bank 0 is at 0xFED81500 and AOAC at 0xFED81E00, in one page, with IOMUX in the page before (coreboot's `acpimmio_map.h`, from memory: not confirmed against AMD's documents or a dump of a real board). Refusing that page would refuse every AMD GPIO controller, the one thing this lane gives on AMD; giving it gives AOAC's power gates too. Left until a real board's map is read: the AML names GPIO's range only, and power's driver touches only its own registers.
- **init keeps its platform handle on a PC.** The third review asked for init to drop its copy. init asks for nothing with it on a PC. It keeps it to hand to a power that is started again, which the seal limits to what was granted before, and to seal it itself if power is given up on. Dropping it would leave a restarted power with no GPIO controller at all.
- **Item 5's busy loop has no host test**: it is init's receive buffer. platform64's `powerwatch platform` checks it: with the old init, the 64-byte message stayed queued and neither channel was closed.
- **The firmware's own memory (EfiReservedMemoryType) is now refused**, as the third review asked. Some firmware marks chipset MMIO with that type (AMD FCH ranges around 0xFED80000 and 0xFEDC0000 on some boards). Where it does, that machine's AMD GPIO and I2C controllers are refused on a UEFI boot (`memory the firmware's map covers`, in power's line), while a BIOS boot (E820 type 2) would grant them. This fails closed, but it may leave the feature unused on some UEFI AMD laptops. Whether to give the firmware's kind inside the place is a decision for the user and MaK-WSL.
- **For MaK-WSL's k217 (OPREGION):** read ASLS once at boot and keep it. A second read is what a lying or changed device would use to move the region onto memory.

- **Real hardware.** Neither a laptop's GPIO controller nor an AMD I2C controller has been driven. On a laptop, read power's `ACPI-only:` lines (granted, or the kernel's refusal) and gpio's `pin ... set` first.
- **gpio and i2chid start on every ACPI PC** (`when acpi`) and wait, idle, where power was granted nothing. A fact for "power was granted a controller" would need power to tell init; not made.
- **More than a node's first range and first line**, and nodes without `reg` (gpio-keys itself), are not described. No board here needs them yet.
- **DMA for a platform device**: none is given. A device-tree device that DMAs (an SoC's own Ethernet, say) needs the IOMMU's stream ID from the tree: K221's lane.
- **Intel's other pad layouts** and **Intel's ACPI-only I2C controllers**: as k220-k245-1 left them.
- **init's table keeps numbers for net.in and disk.in** when net does not run or a disk driver is given up. Both are granted to nobody after that, so nothing is handed a stale number; making them 0 too is left.

## Testing note

- **Reviewed:** each commit's staged diff, before committing. The bases were read again for the seven review findings above, the kernel half against MaK-WSL's rules (mail 589) one by one. The boots' logs were read line by line for the new paths, not only for the tests' greps.
- **Host:** `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu` (794 pass, 3 ignored, after the third review's fixes); `cargo test --release` in devices (192), hid, servicefile (58 + 5), keyring and usb; the bootloader's `make -C tests` (544 checks).
- **Boots:**
  - `make platform64-test`: QEMU with a fake SSDT whose controllers are at 0xFEDC4000 and 0xFEDC6000, in AMD's FCH I2C window (the only one given since the fifth review), where no E820 range is. They were on a pc-dimm at 4 GiB until the third review, then at 0xFEF00000.
    - GPF0 (AMD GPIO, GSI 5 edge) and I2CF (AMD I2C, GSI 3) are granted.
    - GPF1 is refused: another platform device's pages.
    - GPK0 is refused: the IOAPIC's frame.
    - GPR0 is refused: the kernel's own pages.
    - GPH0 is refused: outside the windows given (the PCI hole).
    - power seals the handles after its asks; `powerwatch platform` sends a 64-byte message, then its ask, and init closes both.
    - power says `platform devices: asked by gpio - 1 told` and `asked by i2chid - 1 told`; `powerwatch platform` at the shell is refused; gpio sets pin 0x9 and waits on its line; i2chid finds no working controller at I2CF (nothing is there) and says so.
  - `make aarch64-test`, job `pl061`: the lines of the virt boot above, the power button pressed over QMP.
  - `make hibernate-user64-test`, boots 5 and 6 (the review's bug 5): bob's image made on one CPU is put aside on two (`can never be resumed: put aside as /var/hibernate.failed`), and ann's press then seals her own image.
  - `make thermal64-test`, boot 9: power's lines end in the kernel's answer, and Intel's GPO0 is not asked for, with power saying why.
  - The one-off CRB boot: `-device tpm-crb` over swtpm on `build/image64.iso`; read `[tpm]` and the self-test's line.
  - `make devmgr64-test`, `make usbmany64-test`, `make boot64-test`, `make quickboot64-test`, `make riscv64-test`: as before, with the platform self-test line.
- **By hand:** on QEMU virt (`make run-aarch64`), `system_powerdown` in the monitor: `[pl061] pin 3 fired (QEMU virt's power button)`.
