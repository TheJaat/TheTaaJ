# coverage-floors-2: pkg's and devices' host tests cover the stack's new code, and three display bugs they found are fixed - pkg 98.8% to 100.0% (floor 99), devices 96.6% to 100.0% (floor 100)

## Why

MaK's full test of stack-night-1 (docs/stack/stack-night-1.md, "Still failing") found two crates under their coverage floors (tools/coverage-floor, J96, journal entry 137): **pkg 98.8% of 1667 lines against 99**, and **devices 96.6% of 5309 lines against 100**. The uncovered code was the stack's: j100-updater-1/2 and k106-release-1 in pkg; k217-kms-1/2, k76-devmgr-1, m7-power-1 and usb-mic-1 in devices. This step adds host tests for that code, and fixes the bugs the tests found in the generation 9 display driver. It does not lower a floor.

This branch replaces coverage-floors-1 (e5163e7a4, its first commit here). That commit was tests only and left devices at 99.8%: eight lines no input reached. A review of it confirmed the tests and the bugs below, and asked for the fixes and the dead lines taken out.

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
- **Fix**: tests that check what the code must do there, not only that it runs:
  - pkg: `system::tests::{a_record_keeps_its_links, a_plan_changes_at_most_its_most_files, an_update_being_put_in_place_is_finished_first, a_plan_or_rollback_not_understood_at_boot_touches_nothing, a_rollback_removes_a_cut_off_copy}`, `release::tests::{a_refusal_says_why, a_revoked_list_names_at_most_its_most_keys}`, `developer::tests::a_users_list_names_at_most_its_most_programs`. Each limit is checked on both sides: exactly the most is taken, one more is refused. A path refused in a record is checked by its reason; the same key given twice in a revoked list comes back as the REVOKED_KEYS_MAX keys.
  - devices/kms: 10 tests in kms/tests.rs, e.g. `a_part_past_the_masks_is_refused`: the last part of each kind the masks can name (CRTC 31, encoder 31, plane 63, connector 63) is taken, one past each refused; `a_resource_set_again_is_resized_not_added`; `a_restore_to_a_forgotten_resource_is_not_sent` (the restore says `restored: false` and sends nothing for a resource the driver no longer knows).
  - devices/acpi_cppc: `each_place_a_control_is_written_is_said`, `a_nominal_of_0_has_no_frequency`.
  - devices/table: `a_tables_words_and_numbers_are_checked`, `a_row_without_match_words_and_a_cut_character_are_refused`, `check_refuses_a_class_driver_by_ids_and_a_third_screen`.
  - devices/intel_display: modules at the end of intel_display/tests.rs. `engine_failures` (30 tests) wraps the simulator in `Faulty`, which can hold a status bit stuck or never answer; `port_failures` (26 tests) has `Stuck` (a register bit held), a scripted AUX sink (`Wire`) and a training source that records the levels it drives; `pll_choice` (3 tests, item 5). Each test checks the failure's own reason, what was written before it stopped, and whether the old screen came back.
- **Proof**: `python3 tools/coverage.py pkg devices`: **pkg 100.0% of 1667 lines** (floor 99), **devices 100.0% of 5303 lines** (floor 100), `coverage: every crate at or above its floor`.

### 2. The WRPLL wrote P0 5 as PDIV 7: an HDMI clock of 323-395 MHz would come out 5/7 as fast

- **Evidence**: `Wrpll::for_hdmi(340_000)` chose divider 5 at 9000 MHz. `split(5)` gave `(5, 1, 1)`, and `cfgcr2()`'s PDIV match had no 5, so it fell to `_ => 4`: PDIV 7. That gives 0x171, and the hardware would divide by 7: about 243 MHz instead of 340. `clock_khz()` multiplied p0·p1·p2 = 5, so it reported 340 and hid the error. Divider 5 was chosen for about 323-395 MHz. `check` caps generation 9 HDMI at HDMI_MAX_KHZ (300 MHz), so no screen reached it yet.
- **Cause**: DPLLn_CFGCR2's PDIV has codes for P0 1, 2, 3 and 7 only. The factoring (the same as Linux's skl_wrpll_get_multipliers, whose PDIV switch warns for 5) gives 5 a P0 that cannot be written. The dividers, their factoring and their codes were three separate pieces of code that did not have to agree: EVEN/ODD, `split` and `cfgcr2`'s matches. Six of their lines no divider reached (109, 138, 144-147).
- **Fix**: one const table, `pll::DIVIDERS`: rows of (P, PDIV code, P1, KDIV code), even dividers first. `p0_of` and `p2_of` decode the codes as the PRM lists them, and a const assert checks every row at build time: each code is one the hardware has, P1 fits QDIV, P0·P1·P2 = P, and even rows come before odd ones. `Wrpll` keeps the codes from its row, and `cfgcr2` writes them as they are. The central frequencies are a table with their codes too. **Divider 5 is dropped**: no factoring of 5 other than P0 5 is one the PRM's procedure or Linux uses. P0 1 with P2 5 can be written, but nothing here shows the hardware works with it, so it is not guessed. The clocks only divider 5 made are refused ("no clock the PLL can make").
- **Proof**: `port_failures::wrpll_cfgcr2_decodes_back_to_the_divider_for_every_clock` reads every clock from 20 to 700 MHz (250 kHz steps) the way the hardware reads it: cfgcr2's PDIV, QDIV and KDIV decoded back to P0, P1 and P2. For each, the product must be a divider in the table and must divide the DCO down to exactly the clock asked. It also checks that 340 MHz is refused and that the codes decode as the PRM lists them. The older `wrpll_cfgcr2_encodes_each_divider_and_central_frequency` still holds, so the other dividers are written as before. pll.rs has no unreachable lines now.

### 3. Generation 9 lit a DisplayPort socket on DDI A through transcoder A

- **Evidence**: `enable_steps` chose the eDP transcoder only when the output's kind was `Edp`. A VBT DP_A child that is not internal (a desktop's DisplayPort socket on DDI A) was lit through `Transcoder::for_pipe(pipe)`, transcoder A, with TRANS_CLK_SEL set to DDI A and `ddi_func::port(0)`. Linux's i915 feeds port A only from the eDP transcoder whenever the part has one. On transcoders A-C, DDI A is not one of the ports they drive. The firmware's own setup (`a_displayport_socket_on_ddi_a_is_turned_off_through_the_edp_transcoder`) used the eDP transcoder.
- **Fix**: `transcoder_for(port, pipe)`: DDI A always gets the eDP transcoder, the others their pipe's. `enable_steps` and `release` use it. The eDP input field (pipe B 5, pipe C 6) is keyed on that transcoder, and so is the TRANS_CLK_SEL skip (item 6). The panel's power and backlight stay keyed on the output being a panel (`edp`).
- **Proof**: the DDI-A test now checks the enable side too: the new mode goes on through the eDP transcoder, fed by pipe A, sending DisplayPort to DDI A, with transcoder A never written or turned on, and `read_state` reads the 1280-wide mode back on connector 0.

### 4. GMBUS `read_edid` past the 8-bit index reported success

- **Evidence**: `read_edid` with more bytes than the 8-bit index reaches from `offset` (e.g. 100 bytes from 200) returned `Ok(())` and read nothing. The caller could not tell it from a read.
- **Fix**: it returns the new `gmbus::Error::PastIndex` before writing anything. A read of nothing is still `Ok(())`: nothing was asked for.
- **Proof**: `a_gmbus_read_past_the_8_bit_index_starts_no_cycle`: 100 bytes from 200 is PastIndex with no register written and the buffer untouched. An empty read is Ok and only lets the pins go. One byte from 255 (the last the index reaches) is read and correct. Two bytes from 255 is PastIndex.

### 5. Generation 9 took PLL `pipe + 1` even when another port ran from it

- **Evidence**: `enable_steps` always took PLL `pipe + 1`, and `release` always turned that PLL off. If the firmware left another port (say DDI C) on PLL 2, a new screen on pipe B reprogrammed PLL 2 under it. A failed enable then turned it off. coverage-floors-1's `a_pll_another_port_still_uses_is_kept_running` had to put its screen on pipe B to get around this.
- **Fix**: `free_pll`, the first of PLLs 1-3 that no other port's clock runs from (DPLL_CTRL2: clock on, chosen by software). If none is free, the mode set fails with "all three display PLLs are in use by other ports", as generation 11's `free_combo_pll` does. `release` turns off the PLL the enable took: the port's own if its clock got as far as choosing it, else the first free one, as `enable_steps` chose. It never turns off one another port still uses. `disable`'s check for a shared PLL is now the same function (`pll_used_by_others`).
- **Proof**: in `pll_choice`:
  - `a_new_screen_takes_a_pll_no_other_port_uses`: DDI C is kept on PLL 2. The screen on pipe B takes PLL 1 (freed by the old screen), PLL 2's registers are never written, and DDI C stays on PLL 2.
  - `the_first_free_pll_is_taken`: with DDI C on PLL 1, pipe A takes PLL 2.
  - `no_free_pll_fails_and_touches_none`: DDI C, D and E hold PLLs 1-3. The mode set fails with that reason and no PLL is reprogrammed or turned off. The old screen cannot come back either, since it too needs a PLL, and the result says `restored: false`.
  - `engine_failures::a_pll_that_never_locks_is_let_go_though_no_port_chose_it`: DDI D holds PLL 1, so DDI C's new screen takes PLL 2, which never locks the first time. PLL 2's enable writes go on, off, on: it is turned off between the failed try and the old screen set again on it.

### 6. Two lines no input reaches, written so there is nothing to reach

- `intel_display/mod.rs` `read_state`: `if pipe < PIPES { state.crtcs[pipe] = ... }` became `if let Some(slot) = state.crtcs.get_mut(pipe) { *slot = ... }`. `pipe` is always 0-2, so the old false side never ran.
- `regs::trans_clk_sel(t)` now returns `Option<u32>`, None for the eDP transcoder, which has no TRANS_CLK_SEL. Every caller writes through `if let Some(select)`: combo.rs's enable, disable and release, and mod.rs's disable, release and enable. The `t != Transcoder::Edp` and `!edp` checks are gone, so a caller cannot write a register the eDP transcoder does not have.
- These `if let` lines are on one line each. llvm-cov counts the closing brace of an if whose false side never runs as an uncovered line, and on combo.rs's enable and release, and on `read_state`, the None side cannot happen. Written on one line, the line counts as run when the statement runs. The None side itself is run by every disable and release of the eDP transcoder.

## Tests

Only what was run, on TheJat-WSL, 2026-12-26; cargo runs under `systemd-run --user --scope -p MemoryMax=3G`:

- **`cd pkg && cargo test`: 121 passed**. **`cd devices && cargo test`: 309 passed**.
- **`python3 tools/coverage.py pkg devices`**: pkg 98.8% before, 100.0% after; devices 96.6% before, 100.0% after; "every crate at or above its floor".
- **`cargo clippy --all-targets` in devices**: no new warning (the manual `is_multiple_of` warnings went from 8 to 5). Its lib-test target stops on an error that is already there at e5163e7a4; it is the same before and after.
- **Hand mutations, each applied alone, then put back** - all caught:
  - from coverage-floors-1, 20 on the pkg, kms, acpi_cppc and table lines the new tests cover (system.rs's CHANGES_MAX checks; clean, rollback and confirm's guards; `.part` files; links; REVOKED_KEYS_MAX, REVOKED_MAX, PROGRAMS_MAX; the kms masks; `set_screen`'s replace; the forgotten-resource restore; duplicate timings; cppc's nominal 0 and autonomous "off"; table.rs's 8-byte numbers, upper-case hexadecimal, class-by-ids, a third screen);
  - here, 4 on kms's mask guard: c >= 65, p >= 65, e >= 33 and index >= 31, each caught by `a_part_past_the_masks_is_refused`;
  - and 13 on items 2-5: divider 5 put back as (5, PDIV 0, 1, KDIV 0) (caught: the decode test); PDIV and KDIV shifts swapped; odd dividers tried before even; PDIV 4 decoded as 5 (stopped at build time by the const assert); DDI A not on the eDP transcoder; pipe B's eDP input dropped; TRANS_CLK_SEL not set on enable; the 8-bit bound one more; an empty read refused; `free_pll` ignoring other ports; `pll_used_by_others` counting the port itself; `release` not turning off the PLL it chose before the port chose it; no PLL free taken as PLL 3.
- **`make quickboot64-test`** and **`make screen64-test`**: results in the Testing note. Nothing here reaches the bochs or virtio GPU backends at run time except through kms's common layer. The Intel display paths run only on Intel hardware, which no boot here has.
- `tools/ready-check.py`.

Reviewed: the whole diff read as a reviewer would. The production changes are limited to intel_display (pll.rs, mod.rs, combo.rs, gmbus.rs, regs.rs). Checked:
- `free_pll` and `release` agree on the PLL when an enable stops before choosing.
- `disable`'s shared-PLL rule is unchanged in what it computes.
- The eDP transcoder is never given a TRANS_CLK_SEL write.
- The const assert covers every row.
- The tests use the simulator's time only.

Found and fixed while reviewing:
- A doc comment of `generation()` that had ended up above the new `transcoder_for`.
- A test fault on CFGCR1 that could not tell 74.25 MHz from 148.5 MHz (the same DCO); it now keys on CFGCR2.

## The goals

- Reliable: the updater's limits and refusals, the release key list's limits, and the display drivers' timeouts are now checked, not only written. A wrong HDMI divider, DDI A on a transcoder that cannot drive it, a PLL taken from under another port and a silent GMBUS non-read are fixed, each with a test that fails without its fix.

## Testing note

```
cd pkg && cargo test
cd devices && cargo test
python3 tools/coverage.py pkg devices
make quickboot64-test
make screen64-test
```

`cargo test` ends 121 passed (pkg) and 309 passed (devices). coverage prints `pkg 100.0%` and `devices 100.0%` and `every crate at or above its floor`. quickboot64-test and screen64-test end in a pass.
