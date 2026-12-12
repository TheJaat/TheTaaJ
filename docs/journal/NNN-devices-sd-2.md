# devices-sd-2: eMMC behind the SD host controller (K220)

Branch `devices-sd-2`, MaK-WSL/devices (Track E), 2026-12-10. It is stacked on `devices-sd-1` (not merged yet), which brought `sdhci`.

## Why

Cheap laptops and most boards have no SATA or NVMe disk. Their storage is an eMMC soldered to the board, behind the same SD host controller (PCI class 08.05) that `devices-sd-1` drives. eMMC speaks JEDEC's MMC protocol (JESD84-B51), not SD's: it starts differently and has a 512-byte EXT_CSD register for what the CSD cannot hold. Until now `sdhci` gave up on one at ACMD41 ("no answer").

Searched first (`git log --all`, every branch): nothing on eMMC anywhere. QEMU 10.2 has `-device emmc` on `sdhci-pci`, so a boot test can see it.

The coordinator's conditions (2026-12-10):
- Expose only the user data area. Never switch to or write the boot partitions or the RPMB: on many machines they hold firmware or keys.
- Never set a write-protect or one-time-programmable EXT_CSD bit.
- Read the EXT_CSD as untrusted: the size from SEC_COUNT is checked against the device's capacity class, and zero or absurd values are refused.
- Host-test those refusals.

## What

`sdhci/src/lib.rs`:
- **Telling them apart.** An eMMC in its idle state answers neither SD's CMD8 nor APP_CMD/ACMD41. So a card that gave no CMD8 answer and no answer to the *first* ACMD41 is taken for an eMMC. A card that answered once and then stopped is still a failure.
- **`identify_mmc`**, JESD84-B51 6.4, in order:
  - CMD0, then CMD1 until ready, offering 2.7-3.6 V and sector addressing; the OCR's access mode says which the device uses;
  - CMD2, then CMD3 with the address chosen here (1), CMD9, then CMD7;
  - for MMC 4.0 and later (the CSD's SPEC_VERS ≥ 4), the EXT_CSD read with CMD8, one block through the data path (ADMA2 or PIO), as a read is.
- **The user area only.**
  - PARTITION_CONFIG's PARTITION_ACCESS is checked. If firmware left the device on a boot partition, the RPMB or a general-purpose one, one SWITCH in *clear-bits* mode clears only those three bits. The boot settings beside them (boot enable, boot acknowledge) stay as they are.
  - The EXT_CSD is read again to confirm. A device that stays elsewhere is not used (`Failure::NotUserArea`).
  - Nothing switches *to* any other partition.
- **`switch_allowed`**: the whole list of EXT_CSD changes this driver ever sends. `switch()` refuses anything else before it reaches the device:
  - BUS_WIDTH 0 or 1 (one or four lines);
  - HS_TIMING 0 or 1;
  - PARTITION_CONFIG with PARTITION_ACCESS cleared.

  No write protection, boot write protection, partitioning, its one-time "completed" byte, the RPMB, or HS200. After each SWITCH, CMD13's status is read, and SWITCH_ERROR is a failure.
- **`ext_csd_blocks`**: the size, never taken on faith.
  - A sector-addressed device (by JEDEC, over 2 GiB) must have a SEC_COUNT over 2 GiB in sectors, not 0, and not all ones.
  - A byte-addressed device (2 GiB and under) is sized by its CSD, which must be between 1 sector and 2 GiB. Its SEC_COUNT is not believed.
  - Anything else is `Failure::BadExtCsd(why)`, and the device is not used.
- **Then:** four lines (BUS_WIDTH, and the host's 4-bit bit). High speed if DEVICE_TYPE has 52 MHz: HS_TIMING, the host's high-speed bit, and a 52 MHz clock; else 26 MHz. CMD16 for byte addressing.
- **An MMC before 4.0:** no EXT_CSD, one line, 20 MHz, and the CSD's size (2 GiB at most).
- `identify` now returns the clock to run at. `transfer` is split, so `move_data` can also read the EXT_CSD.
- `Card` gains `mmc`, `ext_csd_rev` and `lines`. `Card::name()` gives six characters for an MMC's CID (bits 103-56) and five for SD's.

`user/src/bin/sdhci.rs`: the start line says `SD 2.0+` / `SD 1.x` / `MMC before 4.0` / `eMMC (EXT_CSD revision N), user area`, and the real number of lines.

`kernel/kernel64/scripts/sdhci-test.sh`: a second boot, the same 16 MiB image as QEMU's `emmc` on `sdhci-pci`. It checks:
- the start line (eMMC, user area, 32768 sectors, four lines, ADMA2);
- that fs finds TaajFS;
- `disk`, `disk check`, and a file read.

## Bugs

1. **The simulator's PIO block counter overflowed on the EXT_CSD's read.** The simulator gives the EXT_CSD the block number `u64::MAX`, and after the block it added one.
   - Evidence: `attempt to add with overflow` in `tests.rs`, from a byte-addressed eMMC read through the buffer port.
   - Fix: `wrapping_add`. The driver was not at fault.
   - Proof: the test passes.
2. **The simulated eMMC refused its first data read.** It set the block length to 0 for every eMMC, but a sector-addressed device's blocks are fixed at 512 and it is never sent CMD16.
   - Fix: 512 for sector addressing, 0 (until CMD16) for byte addressing, as on a real device.
   - Proof: both addressing modes' tests read and write.

## How I checked it

- `cargo test` in `sdhci`: 20 passed, 8 new:
  - `an_emmc_starts_the_mmc_way_on_its_user_area_with_four_lines_at_52_mhz`: the command order, the two SWITCHes, 52 MHz and the host's high-speed bit, the name and maker, a block written and read at the device's last sector.
  - `a_small_emmc_is_addressed_in_bytes_sized_by_its_csd_and_without_high_speed_runs_at_26_mhz`: PIO, CMD16, one SWITCH, two blocks written.
  - `an_emmc_left_on_a_boot_partition_is_sent_back_to_its_user_area_with_its_boot_settings_kept`: PARTITION_CONFIG 0x49 becomes 0x48.
  - `an_emmc_that_stays_on_a_boot_partition_is_not_used`: left on the RPMB, it refuses to move. `NotUserArea(3)`, and no data moved. (The simulator panics if data moves on any partition but the user area.)
  - `an_ext_csd_that_cannot_be_true_is_refused`: SEC_COUNT 0, all ones, 2 GiB, 1 in sector mode; a CSD of 0 or over 2 GiB in byte mode; and three such devices refused at start.
  - `only_the_bus_width_high_speed_and_the_user_area_are_ever_switched`: of all 4 × 512 × 256 possible SWITCHes, exactly five are allowed. Named refusals: BOOT_WP, USER_WP, PARTITION_SETTING_COMPLETED (write and set-bits), the partition sizes, PARTITION_CONFIG written whole or set, and HS200. The simulator also asserts that no other SWITCH ever arrives.
  - `an_mmc_before_4_0_has_no_ext_csd_and_one_line`.
  - `a_refused_switch_is_a_failure` (SWITCH_ERROR in the status).
- The SD tests are unchanged and pass.
- `cargo check --release --bins` for x86_64 and AArch64: clean. `bash -n sdhci-test.sh`.

## Not checked: for the night

No boot tests today (development only, 2026-12-10). Not yet known:
- How QEMU's `emmc` sizes a 16 MiB image: byte addressing with its CSD, which the check expects.
- Whether it has a boot partition by default: harmless, since only PARTITION_ACCESS is read.
- Whether its ADMA2 reads of the EXT_CSD work as an SD read does.

If `sdhci64-test`'s eMMC boot fails on any of these, the sdhci line in `$LOG.emmc` says which.

## What is still missing

- Eight data lines and HS200/HS400 (tuning, 1.8 V).
- The eMMC's cache (CACHE_CTRL: off by default, and this driver leaves it off, so a write is on the device when it stops being busy).
- TRIM/discard (ERASE with TRIM).
- The boot partitions are never shown, by design.

## Testing note

Host tests, done: `sdhci` 20 (8 new), `cargo check --bins` for both CPUs. Boot test, for the next night: `make sdhci64-test` (the SD card boot as before, then the eMMC boot).
