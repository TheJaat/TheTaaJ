# Machine-keyed disk quirks: the machine's SMBIOS names reach the drivers, and Linux's remaining APST and LPM quirks (dmi-quirks-1: K83)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `ahci-alpm-1` merged with Track D's `sysinfo-1` (board.vendor and board.name in machine_info). TheKernel: `dmi-quirks-1`.*

## Why

nvme-apst-1 and ahci-alpm-1 took Linux's quirk lists, but left out the entries the drivers could not key:
- **APST:** Samsung 144d:a802 on two Dell laptops, 144d:a804 on two ASUS boards, and any drive on a Lenovo N60z. These need the machine's SMBIOS names, which `pci.c`'s `check_vendor_combination_bug` compares with `dmi_match`.
- **LPM:** `ATA_QUIRK_WD_BROKEN_LPM` (WD SATA-1 disks, which needs IDENTIFY word 76) and `ATA_QUIRK_NO_LPM_ON_ATI_AND_AMD` (Samsung 860/870/MZ7LH behind an ATI or AMD HBA).

Until now, `nvme.apst=off` and `ahci.lpm=off` were the only ways round them. Track D's sysinfo-1 gives the board's names in `machine_info`, so every entry can now be keyed.

## What changed

- **The base:** ahci-alpm-1 merged with sysinfo-1, in both TheTaaJ and TheKernel.
  - The conflicts were the call numbers in `abi` (MACHINE_INFO 74 beside ENERGY_INFO..SUSPEND), `ipc.rs` (both functions kept), `ahci-test.sh` (ahci-ports-3's lines with sysinfo-1's 16 MiB test disk), the Makefile (both tests), `era-27.md` and `who-does-what.md`.
  - `cargo check` passes on the result.
- **`devices`:**
  - **`DMI_KEYS`** maps Linux's field names to machine_info's keys: `sys_vendor` from `machine.maker`, `product_name` from `machine.product`, `board_vendor` from `board.vendor`, `board_name` from `board.name`.
  - **`machine_words`** turns them into words `dmi.<key>=<value>`. Spaces, `%` and non-printable bytes are written as `%XX`, since a word has no space. **`dmi_value`** decodes a word back.
  - **`driver_options(line, driver, machine, out)`** appends those words after the command line's. The message is sent even when the line has nothing for the driver.
  - The command line's own `dmi.` words are not passed on, so a typed `dmi.sys_vendor=` cannot pose as the firmware.
- **`init`:** reads `machine_info` once, after the command line, and gives the words to both places that send drivers their options: the system disk's driver and `start_target`'s further disks.
- **`nvme`:**
  - `Drive::PciOn(v, d, On)` and `Drive::AnyOn(On)`, where `On::Product(sys_vendor, product)` or `On::Board(Option<board_vendor>, board_name)`. The comparison is exact, as `dmi_match`'s `strcmp`, with trailing spaces aside. An empty name never matches.
  - Five new entries come from `check_vendor_combination_bug` (torvalds/linux 15e8f9651c20), each with Linux's reason in a comment.
  - **`apst_quirk(..., &Dmi)`** returns the strongest quirk when several hold: no APST before no deepest state. Linux ORs them, and no APST wins. On a Lenovo N60z, an Intel 600P therefore gets no APST at all.
  - The driver decodes the four names from its options message.
- **`ahci::lpm`:**
  - Each quirk has a `When`: `Always` (NOLPM), `Sata1` (`(word76 & 0xE) == 0x2`, as `ata_dev_config_lpm`) or `AtiOrAmdHba` (HBA vendor 0x1002 or 0x1022).
  - The quirks added: 7 WD `WDC WD*JD-*` and 3 Samsung entries.
  - `Identity.sata_capability` keeps word 76.
  - `quirk`, `plan` and `Disk::lpm_plan` take the HBA's PCI vendor, which the driver passes from its description.
  - The log says why a quirk held: "as a SATA-1 disk" or "behind an ATI or AMD controller".
- **`nvme-test.sh`:** the q35 boot is given `-smbios type=2,manufacturer=LENOVO,product=LXKT-ZXEG-N6`. Its check is that nvme says `APST: off - the drive on a Lenovo N60z (board LXKT-ZXEG-N6) is known to fail with it`. That proves the whole path end to end: QEMU's table, the kernel's SMBIOS reader, machine_info, init, the options message, nvme's match. The PC boot keeps its "not offered" check.

## How I checked it

- **`nvme` (33, 1 new): `machine_keyed_quirks_need_the_machine`.** Every machine entry, another Dell, no SMBIOS, the board maker compared too, trailing spaces, a longer board name, the N60z for any drive, and no APST beating the 600P's no deepest state.
- **`ahci` (36, 1 new): `the_wd_sata1_and_ati_amd_quirks_hold_only_when_linux_says`.** A WD2500JD as SATA-1 but not as SATA-2, an 860 EVO behind Intel, AMD and ATI, an MZ7LH, and the plan's `Off::Quirk`.
- **`devices` (54, 1 new): `the_machines_names_travel_as_words`.** Encoding and decoding, including `%` and UTF-8; the command line's `dmi.` words dropped; names sent with no options; broken escapes kept.
- **`cargo check --release`** of init, nvme and ahci.
- **Boot tests: for the night** (`nvme64-test`'s q35 boot; `ahci64-test` unchanged).

## Bugs

1. **The Makefile stopped at once: `Makefile:3791: *** recipe commences before first target. Stop.`**
   - **Found** by the detached sweep of 2026-12-10: dmi-quirks-1, ahci-ncq-log-1 and ahci-4kn-1 each ended with rc=2 within a second, before any test ran.
   - **Cause:** this branch's merge of `origin/sysinfo-1` (3d8ccd117) left an empty line inside `TEST64_PARTS`, after `suspend64-test \`. The empty line ended the variable, and the next line, `\tsysinfo64-test \`, became a recipe line with no target.
   - **Fix:** the empty line removed.
   - **Proof:** `make -n test64` parses again (rc 0). ahci-ncq-log-1 and ahci-4kn-1, stacked on this branch, take the fix by merge. The sweep of all three runs again.

## What is still missing

- **Linux's SIMPLE_SUSPEND DMI quirks** (Lenovo C640, the TUXEDO boards). They are about suspend, not APST, and wait for nvme's suspend path.
- **The AHCI host quirks keyed by DMI** in `ahci.c` (e.g. the ASUS P5W DH's SIMG4726 port). None of them is about LPM.

## Testing note

If a real machine's quirk does not hold, run `sysinfo`: its board and machine lines are what the drivers compare, exactly. A firmware that pads with spaces is handled. One that writes a different case is not, as in Linux.
