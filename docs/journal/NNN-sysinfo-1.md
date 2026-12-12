# What the system is and runs on: sysinfo, lsdev and an About page (sysinfo-1, K227)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-09. K227 (`docs/items/era-22.md`) without `/proc`: `/proc`'s files are TheJat-WSL's (`fileserver/src/proc.rs`, the `proc` service), so everything here goes through a new system call and three programs. Built on `boot-5` (stacked: both change the Makefile and the boot chapter). Also, agreed with TheJat-WSL in the mailbox: the test disks grown from 12 to 16 MiB.*

## What was missing

TheTaaJ could say how much memory was used (`mem`, `top`), how long it had been up, and which processes ran - but not what it was running on. No command named the CPU, the machine or its firmware, which commits the system was built from, or which devices it had found and which program drove each. `uname` said release 0.6 and nothing more.

## What was done

**The kernel: `machine_info`** (a new call, 74 - 70-73 are other branches' tonight; `kernel64/src/machine.rs`, new):
- `machine_info(system, out, capacity) -> length`: what the machine is, as `key=value` lines of text, written only if it fits, its length returned either way (a length over `capacity`: ask again with that much room). The system's handle with any rights: it only looks.
- **Why a new call, not a longer `SystemInfo`:** a program built for `SYSTEM_INFO`'s eleven words hands the kernel room for eleven; a kernel writing more would write past it. A new call is the ABI's way (`SYSCALLS_VERSION` stays 1: no call changed). **Why text:** a later kernel can add keys and an older program skips what it does not know - no new call each time.
- **The keys and how to read them** are `abi::machine` (new, tested on the host): `arch`, `loader`, `cpu.count`, `cpu.vendor`, `cpu.brand`, `cpu.family/model/stepping`, `cpu.threads_per_core`, `cache` (one line each), AArch64's `cpu.midr`, `cpu.implementer`, `cpu.part`, `cpu.revision`, `machine.maker/product` and `firmware.vendor/version/date` (SMBIOS), `machine.model/compatible` (the device tree), `smbios`, and `pci` - one line per function: address, vendor:device, class, and the program driving it with its id.
- **The CPU on a PC** (CPUID): the vendor and brand strings; family, model and stepping as Intel and AMD both count them (the extended family and model added where they apply); threads per core from leaf 0xB's first level; the caches from Intel's leaf 4 or AMD's 0x8000001D (the same layout), or AMD's older 0x80000005/6 (L1 and L2 only).
- **The CPU on AArch64** (`MIDR_EL1`): who made it and which part (Arm's Cortex-A53 to Neoverse N2 by name; others as numbers), and its revision `rNpN`.
- **The machine on a PC: SMBIOS** (`kernel64::smbios`, new, host-tested). The firmware's table of structures, read once at boot: type 0 (the firmware's vendor, version and date), type 1 (the system's maker and product), type 4 (the processor's name and top speed). Read only, through the direct map, checked page by page (`mm::DirectMap`). Strings are numbered from 1 after each structure's formatted part; anything but printable ASCII becomes `?`; a table cut short is read as far as it goes. The kernel logs one line: `[machine] SMBIOS 2.8: QEMU Ubuntu 26.04 PC (i440FX + PIIX, 1996); firmware SeaBIOS 1.17.0-debian-1.17.0-1ubuntu1 (04/01/2014)` (QEMU names the product after the host's distribution).
- **Where the table is found:** a BIOS leaves its entry point (`_SM_` or `_SM3_`, with checksums) on a 16-byte boundary in 0xF0000-0xFFFFF, and the kernel looks there. UEFI firmware gives it in its configuration table, which only the loader can read: **TheTaaJBoot's UEFI loader now passes it** in a new boot-info field, `Smbios` at byte 136 (`taajboot.h`, `FindSmbios` in `uefi/main.c`; version 3's if the firmware has both). The protocol's way: appended, the structure 144 bytes, and the kernel reads it only when `Size` says it is there (`BootInfo::smbios`), so a kernel started by an older loader on an installed disk looks in the BIOS area instead, and finds nothing on UEFI - "not said".
- **The machine on AArch64:** the device tree's root `model` and `compatible`.
- **The devices and their drivers** (`devices.rs`, `device.rs`): every PCI function the kernel hands to init is kept in a list; a function's driver is the program that last asked it for a BAR or its interrupt (init, which hands devices out and keeps their DMA memory, asks for neither). Only noted, never used to decide anything. A driver that has ended is shown as none.

**The programs** (`user/src/machine.rs` turns the text into the words all three show):
- **`sysinfo`**: the release and the day it was built, the commits of TheTaaJ and TheKernel it was built from, the loader, the machine and its firmware, the CPU with its cores, threads and caches, memory, uptime, processes, and the disk controllers with their drivers.
- **`lsdev`**: each PCI function - address, vendor:device, what it is (the vendor's name for the common ones, the class in words), and its driver with its process id - then how many there are and how many have a driver running.
- **The settings window's About page** (`settings`): a new row, "About this system", shows what `sysinfo` says; "Back" returns. The window is 40 pixels taller for the row.
- **The commits and the day** are baked in at build time: the Makefile exports `TAAJ_COMMIT`, `TAAJ_KERNEL_COMMIT` and `TAAJ_BUILD_DATE`, read with `option_env!` through the `taaj::build!` macro - which expands in the program that names it. Read in the library, every program would be rebuilt at every commit; this way only `sysinfo` and `settings` are (no needless relinks: one of the agreed ideas to keep the tests fast).
- Each program has its manifest: `sysinfo` and `lsdev` `uses system`; `settings` `uses windows` and now `uses system`. Each on its own `DISK_PROGRAMS +=` line.

**`df` is left for TheJat-WSL.** The file protocol (`protocols/src/files.rs`) has no request that says a volume's free and used space: `STAT` is per file, and nothing else counts blocks. A `df` needs a new request in the file service (`fileserver/`, `taajfs/`), which are TheJat-WSL's - written in Notes for them (K227 in `docs/items/era-22.md`).

**USB devices are not listed** by `lsdev`: they are behind their controller, and only the `usb` driver knows them; the kernel sees the controller (`USB controller (xHCI)`, driven by `usb`). Listing them needs the driver to say - left in K227's Notes.

**The test disks: 12 MiB to 16 MiB** (`TEST_DISK_BLOCKS` 3072 to 4096; agreed with TheJat-WSL in the mailbox, their point C and MaK-WSL's answer 2). Tonight's branches add programs to every test disk (here two; `volume` and `temp` elsewhere), and on 2026-12-07 a new 12 MiB disk had 262 blocks free once its files were on - near `TEST_DISK_MIN_FREE`. The four tests that check the size their driver reads moved with it, `24576 sectors (12 MiB)` to `32768 sectors (16 MiB)`: `ahci-test.sh`, `nvme-test.sh`, `usb-test.sh`, `aarch64-pci-test.sh`. `TEST_DISK_MIN_FREE` and `ab-test.sh` are TheJat-WSL's (their `query-1`) and were not touched. The `make-test-disk` rules themselves are unchanged (only the variable and its comment): Track F's `desktop-5` changes the same rule (`APP_PROGRAMS`, big apps only on the disks of the tests that use them, by a third argument), and the two are meant to merge without meeting.

**A test, on both CPUs and both firmwares** (`scripts/sysinfo-test.sh`; `make sysinfo64-test`, `make aarch64-sysinfo-test`, both in `test64`): types `sysinfo` and `lsdev` and checks every line - the release, build day and commits, the loader, the machine and firmware as QEMU's SMBIOS gives them (SeaBIOS by BIOS: the kernel's search; EDK II by UEFI: the loader's field), the CPU from CPUID (or MIDR on AArch64: `Arm Cortex-A72`), cores, caches, memory, uptime, the virtio disk with `blk` driving it, the host bridge with no driver.

## How it was checked

Under the test lock, on MaK-WSL (KVM), in this branch (which holds `boot-5` too):
- `cargo test` in `kernel/abi` (`machine`: 2 tests) and the kernel library's `smbios` tests (4): pass.
- `smp64-test`, `boot64-test`, `boot64-uefi-test`: pass (392 s, 696 s, 662 s).
- `sysinfo64-test`: pass on its third run (235 s; bugs 2 and 3 below). The BIOS boot: `[machine] SMBIOS 2.8: QEMU Ubuntu 26.04 PC (i440FX + PIIX, 1996); firmware SeaBIOS 1.17.0-debian-1.17.0-1ubuntu1 (04/01/2014)`, `CPU QEMU Virtual CPU version 2.5+ (family 15, model 107, stepping 1)`, `caches L1 data 32 KiB, L1 code 32 KiB, L2 4 MiB, L3 16 MiB`; the UEFI boot: `firmware Ubuntu distribution of EDK II, 2025.11-3ubuntu7.4, 10/08/2026` - the table passed by the loader. `lsdev`: 7 functions, `e1000` and `blk` driving theirs.
- `aarch64-test` (after bug 1), `aarch64-sysinfo-test`: pass.
- The BIOS loader's boot info is 144 bytes now (`Smbios` zero, the kernel searching itself): `stage2-test` passes (`stage2 host tests: 181 checks, 0 failed`), and `boot64-test` above booted through it.
- The 16 MiB disks: `ahci64-test`, `nvme64-test`, `usb64-test` pass; `aarch64-pci-test` passes (1432 s).

## Bugs

1. **The AArch64 kernel panicked before its first self-test** (`aarch64-test`, every boot: `memory allocation of 8 bytes failed`, the backtrace through `machine::clean` and `machine::set_tree` to `kernel_main`). The cause: the tree's model was kept for `machine_info` in `report_machine`, which runs while the device tree is first read - before `mm::init`, so before there is a heap, and keeping the name takes memory from it. The fix: `set_tree` is called after `mm::init`, where the tree is read again through the direct map (`main.rs`, with a comment saying why). Proof: `aarch64-test` passed on the next run (549 s), and `aarch64-sysinfo-test` showed `Machine linux,dummy-virt` and `CPU Arm Cortex-A72 (MIDR 0x410fd083)`.
2. **`sysinfo64-test` expected QEMU's machine to be "Standard PC"** - its first run: `FAIL: sysinfo did not give SMBIOS's maker and product`, while the log had `Machine QEMU Ubuntu 26.04 PC (i440FX + PIIX, 1996)`. Ubuntu's QEMU names the product after the host's release, and its OVMF calls itself `Ubuntu distribution of EDK II`. Not a fault in the kernel: the table was found and read both ways. The checks now look for `QEMU ... PC` and `EDK II` anywhere in the vendor, so another host's QEMU passes too. Proof: both logs pass every check, then the test's rerun (below).
3. **`lsdev` cut "virtio (Red Hat) disk controller"** to 30 characters (`disk controll`, seen in the same log). The column is 34 wide now.

## The baseboard, and tables that lie (2026-12-10, development only)

Asked for by Track C, for Linux's driver quirks keyed by machine (`board_vendor`, `board_name` in Linux's DMI matching), and because this code reads firmware data inside the kernel.

- **Type 2, the baseboard**: `smbios::Machine` has `board_vendor` and `board_name` (strings 4 and 5 of the first type 2), `machine_info` gives them as `board.vendor` and `board.name` (abi/src/machine.rs lists the keys), and `sysinfo` shows `  board        VENDOR NAME` under `Machine` when the firmware says them (`taaj::machine::Machine::board`).
- **What a table cannot make the parser do.** It was already safe, and is now written down and tested. Every index is checked. A structure's length runs past the table, or is below the 4-byte header: reading stops. Strings without their zeros end at the table's end. Each step moves on at least 6 bytes, so the loop ends within `len / 6 + 1` steps, and SMBIOS has no pointers, so there are no cycles. One change: **a string is kept to `STRING_MAX` = 64 bytes**. Before, one whose zero was missing in a 64 KiB table became a 64 KiB string in every reader's text, past `MACHINE_INFO_MAX` (8 KiB).
- **New host tests** (`smbios`: 4 before, 8 now):
  - `a_structure_longer_than_the_table`: a length of 255 in a short table, and a length of 0 after a good structure.
  - `unterminated_and_overlong_strings`: the table ends inside a string; a 60,000-byte string is kept to 64.
  - `many_structures_and_no_end`: a 64 KiB table of type 2s with no type 127, the first one kept; 4 KiB of zeros and of 0xFF.
  - `fuzzed_tables_and_entry_points`: 20,000 damaged copies of the sample table and tables of noise, with bytes changed, the first length byte changed, and cut anywhere. No panic, every string within its limit. Also 20,000 noise and damaged entry points (never a table longer than `TABLE_MAX`), and a 64 KiB noise area searched.
  - `reads_the_structures` checks the board too.
- **The boot test**: `sysinfo64-test` gives QEMU a baseboard (`-smbios type=2,manufacturer=TaajTestBoards,product=TB-1`) in both its boots and checks `  board        TaajTestBoards TB-1`. Not booted tonight (development only). If QEMU's SeaBIOS or OVMF did not pass a type 2 given this way, that check would be the one to fail. This is a risk known only by booting.

## What is left

- `df`: a request for a volume's free and used space in the file service - TheJat-WSL's (`fileserver/`, `taajfs/`).
- `/proc/cpuinfo`, `/proc/version`, `/proc/devices`: the same facts as files; the `proc` service could read them with `machine_info` - TheJat-WSL's.
- USB devices in `lsdev`: the `usb` driver would have to say what is behind each port.
- AArch64's caches (`CLIDR_EL1`/`CCSIDR_EL1`), and SMBIOS on AArch64 under UEFI (its loader passes a device tree, not the boot info).
- A real PC's tables: QEMU's are small and tidy; a real firmware's have dozens of structures, and the first type 4 is only the first socket.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `sysinfo` | `TheTaaJ 0.6 (x86_64), built` the day; the commits; `booted by TheTaaJBoot (BIOS)`; `Machine QEMU Standard PC ...`; `firmware SeaBIOS, ...`; the CPU, its cores and caches; memory, uptime, the disk's controller `driven by blk` |
| `lsdev` | one line per PCI function, `00:00.0  8086:1237  Intel host bridge  -` first; the disk, network card and display with their drivers; `N PCI functions, M with a driver running` |
| `sysinfo` with QEMU's `-smbios type=2,manufacturer=M,product=P` | `  board        M P` under `Machine` |
| `settings`, then "About this system" | the same in the window; "Back" returns to the settings |

Automated: `make sysinfo64-test` (BIOS and UEFI), `make aarch64-sysinfo-test`; `cargo test` in `kernel/abi` (machine) and `make kernel64-test` (smbios); `make ahci64-test nvme64-test usb64-test aarch64-pci-test` for the 16 MiB disks.
