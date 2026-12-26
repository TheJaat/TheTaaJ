# coverage-floors-1: pkg's and devices' host tests cover the stack's new code - pkg 98.8% to 100.0% (floor 99), devices 96.6% to 99.8% (floor 100: eight unreachable lines left)

## Why

MaK's full test of stack-night-1 (docs/stack/stack-night-1.md, "Still failing") found two crates under their coverage floors (tools/coverage-floor, J96, journal entry 137): **pkg 98.8% of 1667 lines against 99**, and **devices 96.6% of 5309 lines against 100**. The uncovered code was the stack's: j100-updater-1/2 and k106-release-1 in pkg; k217-kms-1/2, k76-devmgr-1, m7-power-1 and usb-mic-1 in devices. This step adds host tests for that code. It does not lower a floor, and it changes nothing outside `#[cfg(test)]`.

Before starting: no branch carries this work. `origin/devices-cover-1`, `devices-cover-2`, `keyring-cover-1` and `coverage-skip-1` are merged in main; `heap-coverage-1` is in stack-night-1 and covers the heap crate only. Built on `origin/stack-night-1` (caa700246, TheKernel cc28ac63).

## Bugs

### 1. The stack's new pkg and devices code had no tests for its error paths

- **Evidence**: on stack-night-1 (caa700246), `python3 tools/coverage.py pkg devices` gave pkg 98.8%, 20 lines uncovered, and devices 96.6%, 180 lines uncovered. Read from the same run's llvm-cov export (test items left out, as coverage.py counts them):
  - pkg/src/system.rs 168, 209, 312, 482, 518, 591, 619, 628, 672, 677: links in a record; a plan of more than CHANGES_MAX files (read, and made); clean, rollback and confirm refused while a plan or a rollback is in place; a cut-off `previous/N.part` removed by a rollback; a plan or rollback that cannot be read at boot;
  - pkg/src/release.rs 73-80, 176, 205: `Refusal`'s words; a revoked list over REVOKED_KEYS_MAX keys, and over REVOKED_MAX bytes;
  - pkg/src/developer.rs 230: a user's list over PROGRAMS_MAX programs;
  - devices/src/kms (29 lines): `Refused::why`, the connectors' names, parts past the u32/u64 masks, a timing given twice, `State::one` off the end, the trait's default flip, QEMU's VGA off at start, a borrowed control queue, a resource set again, a restore to a forgotten resource;
  - devices/src/acpi_cppc.rs (9): where each control is written (port, memory, fixed, not supported, another space), autonomous selection off or through a register, a nominal of 0;
  - devices/src/table.rs (15): `pci-list` and `mmio` with two words, too many words on a line, nine-digit numbers, upper-case hexadecimal, `Ids`' slice and Debug, a class driver matched by ids, a third screen;
  - devices/src/intel_display (127): the display engine's timeouts and refusals - GMBUS, the core's start, panel power, VBT children, the power wells, PLL power and lock, transcoders and port buffers that never stop or start, AUX retries and NAKs, DPCD refusals, link training that never equalizes, buffer translation tables past their entries, the WRPLL and combo PLL encodings.
- **Cause**: those branches only run when the hardware or a file misbehaves, and the branches' tests did not make them misbehave.
- **Fix**: 77 tests that check what the code must do there, not only that it runs:
  - pkg: `system::tests::{a_record_keeps_its_links, a_plan_changes_at_most_its_most_files, an_update_being_put_in_place_is_finished_first, a_plan_or_rollback_not_understood_at_boot_touches_nothing, a_rollback_removes_a_cut_off_copy}`, `release::tests::{a_refusal_says_why, a_revoked_list_names_at_most_its_most_keys}`, `developer::tests::a_users_list_names_at_most_its_most_programs`. Each limit is checked on both sides: exactly the most is taken, one more is refused.
  - devices/kms: 10 tests in kms/tests.rs, e.g. `a_part_past_the_masks_is_refused` (a 33rd CRTC, an encoder 32), `a_resource_set_again_is_resized_not_added`, `a_restore_to_a_forgotten_resource_is_not_sent` (the restore says `restored: false` and sends nothing for a resource the driver no longer knows).
  - devices/acpi_cppc: `each_place_a_control_is_written_is_said`, `a_nominal_of_0_has_no_frequency`.
  - devices/table: `a_tables_words_and_numbers_are_checked`, `a_row_without_match_words_and_a_cut_character_are_refused`, `check_refuses_a_class_driver_by_ids_and_a_third_screen`.
  - devices/intel_display: two modules at the end of intel_display/tests.rs. `engine_failures` (29 tests) wraps the simulator in `Faulty`, which can hold a status bit stuck or never answer; `port_failures` (25 tests) has `Stuck` (a register bit held), a scripted AUX sink (`Wire`) and a training source that records the levels it drives. Each test checks the failure's own reason, what was written before it stopped, and whether the old screen came back.
- **Proof**: `python3 tools/coverage.py pkg devices` after: **pkg 100.0% of 1667 lines** (floor 99, met); **devices 99.8% of 5309 lines** (floor 100, still under by the 8 lines in item 2). `cargo test`: pkg 121 passed, devices 304 passed. 20 hand mutations of the production lines the new pkg, kms, acpi_cppc and table tests cover, each applied alone and then put back, were all caught (Tests).

### 2. devices cannot reach 100% without changing code: eight lines no input reaches

Each of these was checked by reading the callers, not taken on trust:

- devices/src/intel_display/mod.rs 555: the false side of `if pipe < PIPES` in `read_state`. `pipe` comes only from `Transcoder::pipe()` or the eDP input match, and both give 0, 1 or 2; PIPES is 3.
- devices/src/intel_display/combo.rs 292: `combo_disable` for the eDP transcoder skips TRANS_CLK_SEL. On generations 11 and 12 `check` refuses any change to the panel's pipe ("the laptop's panel keeps the firmware's mode"), so through `Kms` it is never called with the eDP transcoder.
- devices/src/intel_display/pll.rs 109, 138, 144-147: `split` never returns P0 1 (109); every even divider in EVEN splits (138, `_ => None`); the odd dividers 15, 21 and 35 are never chosen, because an even neighbour always fits when they would (14/16, 20/24, 32/36: checked over 25-700 MHz), so 144-146 do not run; 147 is ODD's remaining `_ => None`.

To meet the floor of 100, these need a code change: the guards removed or made `debug_assert`s, or the floor lowered by hand with a reason. Both go beyond this step's brief, so this is left for a decision.

### 3. Found, not fixed (outside the brief: no test fails today)

- **WRPLL P0 5 written as PDIV 7** (pll.rs 143 and 112): for divider 5, `split` gives `(5, 1, 1)`, and `Wrpll::cfgcr2` has no case for P0 5, so it writes PDIV 4, which means P0 7. `Wrpll::for_hdmi(340_000)` picks p 5 at 9000 MHz, and `cfgcr2()` is 0x171. The hardware would divide by 7 (about 243 MHz instead of 340). `clock_khz()` multiplies p0·p1·p2 = 5, so the error does not show there. Divider 5 is chosen for about 323-395 MHz, and `check` caps generation 9 HDMI at HDMI_MAX_KHZ = 300 MHz, so it is not reached today. A likely fix is `(1, 1, 5)`, to be checked against the PRM before HDMI above 300 MHz is allowed.
- **DisplayPort on DDI A through transcoder A** (mod.rs `enable_steps`, near 853; medium confidence): on generation 9, a VBT DP_A socket that is not internal has kind DisplayPort, not Edp, so it is enabled through `Transcoder::for_pipe(pipe)` with `ddi_func::port(0)`. On Skylake-era parts, i915 feeds port A only from the eDP transcoder. `a_displayport_socket_on_ddi_a_is_turned_off_through_the_edp_transcoder` checks only the disable and that the apply returns Ok, because the simulator accepts either.
- **GMBUS `read_edid` of nothing reports success** (gmbus.rs 46-47): an empty buffer, or one past the 8-bit index, returns `Ok(())` without reading. The one caller (`edid()`) never asks for either. `a_gmbus_read_past_the_8_bit_index_starts_no_cycle` pins this behaviour.
- **A PLL shared by two ports** (mod.rs `enable_steps`): a new screen always takes PLL `pipe + 1` without checking whether another port still uses it. Only matters if the firmware left two ports on one PLL.

## Tests

Only what was run, on TheJat-WSL, 2026-12-26; cargo runs under `systemd-run --user --scope -p MemoryMax=3G`:

- **`cd pkg && cargo test`: 121 passed**; `cargo clippy --all-targets`: nothing in the new tests (two older warnings in system/tests.rs at 308 and 522).
- **`cd devices && cargo test`: 304 passed**.
- **`python3 tools/coverage.py pkg devices`**: pkg 98.8% before, 100.0% after; devices 96.6% before, 99.8% after (Bugs, 1 and 2).
- **20 hand mutations, all caught**: system.rs's CHANGES_MAX check, in parse and in plan (+1 each); `clean` without PLAN; `rollback` without its PLAN check; `confirm` without BACK; `undo` leaving `.part` files; `link` read as a file; release.rs REVOKED_KEYS_MAX (`>`); REVOKED_MAX (+1); developer.rs PROGRAMS_MAX (`>`); kms's mask check (`index > 32`); `set_screen` without its replace; the commit's "no screen resource" left unsaid; `modes_of` keeping duplicates; cppc's nominal 0 guard; autonomous "off" left unsaid; table.rs's 8-byte numbers (9); upper-case hexadecimal dropped; a class driver by ids taken; a third screen taken.
- **`make quickboot64-test`**: passed (the boot for use reached the shell in 2.050 s).
- `tools/ready-check.py`.

Reviewed: the whole diff read as a reviewer would, every hunk inside `#[cfg(test)]` code. No production line changed. The new tests use no real hardware, files outside testdata, threads or clocks (only the simulator's time). One test changed after review: `a_resource_set_again_is_resized_not_added` set its two resources in the order that made a mutant without the replace pass, and now uses the order that catches it.

## The goals

- Reliable: the updater's limits and refusals, the release key list's limits and the display drivers' timeouts are now checked, not only written. Three likely display bugs were found and are written down (Bugs, 3).

## Testing note

```
cd pkg && cargo test
cd devices && cargo test
python3 tools/coverage.py pkg devices
make quickboot64-test
```

`cargo test` ends 121 passed (pkg) and 304 passed (devices). coverage prints `pkg 100.0%` (floor 99) and `devices 99.8%` (floor 100, BELOW ITS FLOOR because of the 8 unreachable lines in Bugs, 2). quickboot64-test ends in a pass.
