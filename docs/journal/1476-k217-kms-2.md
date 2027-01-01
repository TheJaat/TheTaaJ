# k217-kms-2: the screen back after a sleep, virtio-gpu on the common layer, and Intel's generations 11 and 12

*Journal entry · TheJat-WSL, 2026-12-25. K217, step 2 of the graphics cards' drivers (handed over by MaK-WSL, mail 583; claimed as k217-kms-2), on k217-kms-1. TheTaaJ: devices/src/kms/{mod,bochs,virtio_gpu,tests}.rs, devices/src/intel_display/{mod,regs,aux,pll,bringup,panel,combo,vbt,buf_trans,tests}.rs, user/src/bin/{gpu,igfx,init}.rs, fuzz/Cargo.lock, K217's row, docs/milestones/real-pc-list.md. No kernel change (the kernel stays at k217-kms-1's 4b3ce63a).*

## Before starting

- **The row** (docs/items/era-15.md, K217) lists k217-kms-1 as built and unmerged, and leaves "a resume path", "generations 11/12's PLLs and PHYs" and "virtio-gpu modes".
- **The journals:** 1073-1074 (edid-1, edid-2), 1302-1304 (k217-cta-1, k217-modes-1, k217-displayid-1, merged) and NNN-k217-kms-1 (MaK-WSL, unmerged). k217-kms-1's "Not verified" ends with the resume: after a wake init asks only bochs for the screen again, and on a real PC "this needs igfx's own resume path". It also says virtio-gpu "was not moved", left "for the step that gives `gpu` modes".
- **The branches:** origin/k217-kms-1 is not in origin/main (2 commits past it; its kernel 4b3ce63a is 2 past TheKernel's main). This branch starts from it in both repos; origin/main merged in both (already up to date: k217-kms-1 sits on night-r5-1, main's tip).
- **Other lanes:** MaK-WSL's k229-compose-1 (and k229-blend-1, not pushed) change user/src/bin/gpu.rs's struct, `start`, `hello` and `flushes_loop`, and init.rs near `launch_gpu`. This branch touches none of those: in gpu.rs only `main`'s scanout step, `screen_power`, `relayout` and `several`; in init.rs only `ask_screen_back` and its call, and (second review) the PCI loop's ISA bridge record, the service launch's igfx case and `start_with_arguments` - not `launch_gpu`. No field added to `Gpu` (k229 changes its constructor line), no `extern crate alloc` (k229 adds one).
- **No new numbers:** no abi or display number taken.

## Why

K217 step 2, as handed over:

1. **The screen after a sleep, on Intel.** At boot the firmware's GOP starts Intel's display engine and lights a screen; igfx keeps it. After S3 the whole engine is reset (power well 1, the core clock and its PLL, the data buffer, every pipe, port and PLL), and the firmware's resume path, unlike its boot, does not start it again: that is the driver's work. init starts igfx again after a wake with the other drivers (`restart_after_resume`), but asked only bochs for the screen, and an igfx started again would have found nothing it could set.
2. **One KMS interface for every display driver.** bochs moved onto `devices::kms` in step 1; virtio-gpu still sent SET_SCANOUT by hand in four places.
3. **Generations 11 and 12.** Step 1 refused every mode change on Ice Lake and Tiger Lake: their clocks and ports differ from generation 9's.

## The design

### igfx after a sleep

- **init** asks the driver `screen_driver` names - bochs or igfx - for the mode it had (`ask_screen_back`, the same "WxH" `mode` sends, on the channel both serve as "screen.mode"). For bochs nothing changes, not even the log line the suspend test reads.
- **igfx at start** checks whether the display core runs (`bringup::core_up`: power well 1's state, the core clock PLL's lock, the data buffer's power). At boot it does, and nothing is written, as before. After a sleep it does not, so igfx starts it (`bringup::start_core`, generation 9, Vol 12's "Sequences to Initialize Display" in order):
  1. the PCH reset handshake (NDE_RSTWRN_OPT);
  2. power well 1 and the misc I/O, their states and power gate 1's fuse distribution waited for;
  3. DPLL0 at link rate 810 (VCO 8100 MHz), on and locked; the power controller asked to prepare (the mailbox's CDCLK command, data 3, until it answers ready, up to 3 ms); CDCLK_CTL at the highest core clock the part's DFSM fuses allow; the power controller told the voltage for it;
  4. the data buffer powered.
- **A laptop's panel** answers on AUX only with its VDD on. When the VBT names an internal panel (or there is no VBT), igfx forces VDD and waits T3 before the probe (`panel::vdd_on`); a lit panel is left alone (nothing written), and VDD is let go if no panel is found.
- **The mode** is then set from nothing, through `Kms::apply` as any other: no output runs, so there is no disable, only the enable sequence. Two things are new for that:
  - **A dark panel may be lit**, on generation 9, at its own mode (the EDID's first): `check_modeset` used to refuse every eDP mode set. A lit panel still keeps the firmware's mode (`check` refuses taking it off its pipe, and the same timing on the same pipe is only a plane change).
  - **generation 9's eDP enable** (`enable_steps`): the panel powered first (`panel::power_on`: the sequencer's delays set to the eDP specification's longest when the sleep cleared them, the power target on, the sequencer waited for, VDD's force let go); then the eDP transcoder (no TRANS_CLK_SEL: it runs from DDI A's clock; its input pipe in TRANS_DDI_FUNC_CTL), DDI A with its four-lane strap set again (the sleep cleared it), training as for DisplayPort; the backlight last (`panel::backlight_on`: the PWM's period and duty kept if they survived, else 200 Hz at full duty; the PWM on; the sequencer's backlight bit). A failed enable turns the backlight, power and VDD off again (`release`).
- **The GTT** is written again by every plane update, so the entries the sleep lost come back with the mode.
- **The drive levels** (DDI_BUF_TRANS, emptied by the sleep) are written on every enable, as Linux's i915 does: for DisplayPort the part's table (Skylake or Kaby Lake - Coffee and Comet Lake use Kaby Lake's - desktop, U or Y, `buf_trans::Part::of` the PCI id), or for a panel whose VBT asks for it (blocks 40 and 27, version 173) the low-voltage-swing eDP table, nine entries (ten on DDI A); for HDMI entry 9, the VBT's level (version 158) or the table's default. The lane reversal the VBT gives (version 184) goes into every DDI_BUF_CTL write.
- **The PCH** (its ISA bridge's id, from init: `panel::Pch::of_isa_bridge`; see bug 13): Sunrise Point's panel sequencer has PP_DIVISOR (its reference divider and the power cycle delay) and a PWM in 16ths of 24 MHz in BLC_PWM_PCH_CTL2; Cannon Point's (Coffee and Comet Lake) has no PP_DIVISOR - T12 in PP_CONTROL's 8:4 - and a PWM of whole raw clocks (19.2 or 24 MHz, SFUSE_STRAP) with its period and duty in two registers.
- **A forced VDD** with no mode asked is let go after 10 s (`release_idle_vdd`; igfx waits for its deadline alongside the requests).
- **A part whose core reads as off** (generations 11-12, whose core start is not written) keeps the firmware's screen as before, rather than igfx failing (`bringup::ensure_core`).

### virtio-gpu on `devices::kms`

`devices::kms::virtio_gpu::VirtioGpu`: one connector (virtual, any size, its monitor's sizes listed when known), one encoder, one CRTC and one plane per scanout, each wired only to its own. A framebuffer is a rectangle of the screen's resource: its address is the byte offset of the rectangle's corner (y × pitch + x × 4), its pitch the resource's row. The backend's check refuses a rectangle outside the resource, another pitch, or a mode not the rectangle's size; the commit is one SET_SCANOUT per scanout that changed, those going off first (resource 0, an empty rectangle), through the driver's own `Scanouts::set_scanout`. The backend holds no queue and writes no memory, so it is host-tested.

A framebuffer names its resource (`Framebuffer::memory`, 0 for the other drivers' one memory): the same rectangle of another resource is a change the commit sends. The backend knows two resources, the old and the new, so a restore can set the old one back; the commit sends every change even after a refusal and says the first one; a scanout the device does not have is refused, not dropped.

`gpu` now sets scanouts only through `set_scanouts` (a `Kms` over `VirtioGpu<&mut Gpu>`, from the resource and layout shown to what is wanted; `gpu.shown` and `gpu.scanouts` always what is shown afterwards, `gpu.resource` changed only on success; scanouts at or past the device's outputs refused; each monitor on its own scanout number): the single screen at start, `several`'s side-by-side layout, `relayout`'s off-then-on, and `screen_power`'s off and on. If the device refuses a scanout, `Kms::apply` sets the old layout again, where before the loop stopped with the earlier scanouts set. `relayout` also turns off the scanouts `gpu.shown` names: before, it turned off scanouts 0 to n-1, the wrong ones after `several` left a gap (scanouts 0 and 2 enabled). The resources stay `gpu`'s own, made and freed around each apply as before; no field was added to `Gpu`.

### Generations 11 and 12: the combo PHY ports

`combo.rs`, from Ice Lake's and Tiger Lake's Vol 2c and Vol 12, for the ports with a combo PHY (Ice Lake's DDI A-B, Tiger Lake's A-C):

- **the PLL** (DPLL0 or DPLL1, one no other port uses; a firmware's choice past them is not taken for one): its power on first, then DPLL_CFGCR0 (the DCO in reference clocks: integer and a 15-bit fraction) and DPLL_CFGCR1 (P, Q, K, the central frequency), then on and locked. `pll::Combo` makes HDMI's by the PRM's search (the divider whose DCO, 5 × the pixel clock × the divider, is within 7998-10000 MHz and nearest 8999), and DisplayPort's from an 8100 MHz DCO (RBR divider 10, HBR 6, HBR2 3). The reference is read from DSSM (24, 19.2, or 38.4 halved).
- **the port's clock**: DPCLKA_CFGCR0, the PLL chosen and then, in a second write, the clock let on.
- **power**: the port's I/O well and, for DisplayPort, its AUX well (also requested in the probe, before AUX is used); pipe B's wells 2-3, pipe C's 2-4 (Tiger Lake's pipe A none), each well's fuses waited for.
- **Tiger Lake's DisplayPort**: TRANS_DDI_FUNC_CTL's port, mode and lanes set (not enabled) before the buffer and training, since its DP_TP_CTL reaches the port only through it (Vol 12's 7.a-7.b); the idle patterns waited for on every port but generation 11's DDI A.
- **the PHY's lanes**: PORT_CL_DW10's static power down.
- **Tiger Lake's** DP_TP_CTL and DP_TP_STATUS are the transcoder's; its TRANS_CLK_SEL and TRANS_DDI_FUNC_CTL name the port plus one, a bit lower (`Generation::clk_sel_port`, `func_port_bits`).
- **the data buffer**: its first slice, 1024 blocks.
- **the drive levels are not written**: a combo PHY's swing and pre-emphasis come from tables per link rate in its PORT_TX registers. The firmware's (or the PHY's own) are kept, and link training tells the sink so (`aux::Source::fixed`: level 0, both maximums reached). A sink that needs more does not train, and the old screen is set again.
- **the disable** reads what to undo from the registers, as generation 9's: DPCLKA_CFGCR0 says which PLL the port used, and it is turned off only if no other port uses it.

Refused, with a reason and nothing written: the Type-C ports, an eDP panel on these generations, HDMI above 340 MHz (that needs scrambling), and HDMI clocks the PLL cannot make (93% of 25-340 MHz in 250 kHz steps can be made; the gaps are above 200 MHz, between dividers 6 and 8).

## Bugs

1. **Link training's clock recovery could loop forever.**
   - **Evidence:** the first run of the new Tiger Lake test, where the sink asks for swing 1 and the combo PHY gives only 0, never ended (cargo test killed at its 300 s timeout).
   - **Cause:** `aux::train` counted tries "at the same swing" by comparing the swing the sink *asked for* with the one driven. A request past the source's maximum is clamped, so the two never match and the count never reaches 5. Step 1's generation 9 code has the same hole: a sink asking for swing 3 (above `MAX_SWING`, 2) would hang igfx.
   - **Fix:** the count compares the swing that will be driven (after `clamp`) with the last one.
   - **Proof:** `a_sink_that_wants_more_swing_than_a_combo_phy_gives_keeps_the_old_screen` ends with "the DisplayPort link did not train" and the old HDMI screen back. The mutant that counts the asked swing again hangs it (killed at 240 s).
2. **Read-only PLL state bits were written back.**
   - **Evidence:** once the simulated engine reported the lock bit (30) in LCPLL/WRPLL_CTL and DPLLn_ENABLE as the hardware does, the disable and release sequences wrote it back (`enable & !ENABLE`), as step 1's bug 3 did for other registers.
   - **Fix:** the lock and power-state bits masked before every write-back.
   - **Proof:** the HDMI and Tiger Lake sequence tests expect the exact values.
3. **`relayout` turned off the wrong scanouts after a gap.** Found in review, not run: it turned off scanouts 0..n-1 by number, while `several` may have shown 0 and 2. Now the ones `gpu.shown` names are turned off (see the design).
4. **A redundant rule.** A hand mutant that dropped the "panel already lit" clause from the eDP check survived. It was equivalent: `check`'s rule for an old eDP pipe refuses the same cases first. The clause was removed and the comment says why.

### Bugs found by review

An independent review of the first version found these; each is now modelled in the simulated engine, the test failed before the fix (or the code was not there), and passes after.

5. **Clock recovery had no total bound** and kept going at the maximum swing. Now i915's: at most 10 tries (DPCD 1.4) or 80, the fifth at the same swing or one after the maximum ends it (`clock_recovery_ends_whatever_the_sink_asks`).
6. **Tiger Lake trained a link it had not routed**: TRANS_DDI_FUNC_CTL was written after training, so the transcoder's DP_TP_CTL reached no port. The simulated sink now sees patterns only through that routing.
7. **Generation 9's drive tables were never written**, and a sleep empties them: after a wake the ports sent nothing a monitor locks to. The simulated sink and HDMI monitor now need the selected entry filled (`a_displayport_screen_comes_back_after_a_sleep_with_its_drive_tables`, the HDMI and panel sleep tests).
8. **Coffee and Comet Lake laptops got Sunrise Point's panel registers**: PP_DIVISOR (absent on Cannon Point) and a PWM period 16 times too short in the wrong register (`a_cannon_point_laptops_panel_is_lit_by_its_own_registers`; writing PP_DIVISOR there is a violation in the simulation).
9. **`gpu` lost the scanout numbers**: `main` compacted the enabled scanouts, so outputs 0 and 2 lit scanouts 0 and 1, and `relayout` put monitor i on scanout i. Now (scanout, rectangle) pairs throughout.
10. **A refused layout restored only "all off"** (`set_scanouts` was given an empty old layout), and the commit stopped at the first refused scanout, so the restore could not get past it; a scanout past the device's was silently dropped; a new resource over the same rectangles was not sent (`a_new_resource_over_the_same_rectangles_is_set_and_restored`, `a_restore_goes_on_past_a_refused_scanout`).
11. Weaker ones, also fixed: pipes B and C's power wells on Ice and Tiger Lake (C needs well 4); the idle-pattern wait skipped only on generation 11's DDI A; power gate 0's fuses waited for before power well 1, gate 2's before use; the panel's power cut only after its transcoder and port stop (T10); a forced VDD let go when no mode comes; the lane reversal restored from the VBT; the combo PLL's odd HDMI dividers (3, 5, 7, 9, 15, 21: 250.25 and 340 MHz now made); a firmware PLL index past the two combo PLLs not touched; a part whose core reads as off keeps its screen; equalisation and clock recovery wait the sink's TRAINING_AUX_RD_INTERVAL; a VBT's DP_A socket that is not a panel taken as DisplayPort.

### Bugs found by second review

A second independent review checked the first round's fixes against i915 (the tables and their choice, the VBT offsets, clock recovery, Cannon Point's registers, the power wells, Tiger Lake's order, gpu's restores) and found these. Each is now modelled in the simulation, with a test that failed first.

12. **A reversed narrow link on a combo PHY powered its own lanes down.** DDI_BUF_CTL got the reversal, but PORT_CL_DW10 still powered down lanes 1-3 (one lane) or 2-3 (two), and reversed the link uses the PHY's lane 3, or lanes 3-2. Now i915's masks for a reversed port, 0-2 and 0-1 (intel_combo_phy_power_up_lanes: PWR_DOWN_LN_2_1_0, PWR_DOWN_LN_1_0, read in its source; the review's 0xB is the DSI mask). The simulated PHY passes a link only on lanes that are powered (`a_reversed_narrow_link_on_a_combo_phy_powers_its_own_lanes`).
13. **The PCH was guessed from the graphics' id**, and it numbers the GMBUS pins too: on Cannon Point, DDI B is pin 1, C 2, D 4, and a VBT's pin 3 means pin 4 and its 4 pin 3 (i915's gmbus_pins_cnp, cnp_ddc_pin_map). So no HDMI monitor's EDID was ever found on a Coffee or Comet Lake, and Z370 or H410/B460 boards got the wrong PCH. init now records the first Intel ISA bridge (class 06, subclass 01) among the PCI functions the kernel hands it, and starts igfx with the argument `pch=DDDD` on an arguments channel (abi::startup::ARGUMENTS, as `hibernate` gets its own; no new number, no kernel change). igfx maps it as intel_pch_type does (`Pch::of_isa_bridge`: SPT, SPT-LP, KBP and CMP-V to Sunrise Point, CNP, CNP-LP, CMP and CMP2 to Cannon Point). It guesses from its own id only when it is not told, and says so. The one choice drives the panel's registers and the pins (`cannon_points_gmbus_pins_are_its_own`).
14. Weaker ones, also fixed: the lane reversal the firmware left in DDI_BUF_CTL is kept with the VBT's (i915's saved_port_bits), for boards without a VBT or with one older than version 184; equalization uses training pattern 3 when the sink takes it (DPCD 0x002 bit 6, as i915 does whatever the rate), and the simulated HBR2 sink that takes it locks only to it (`an_hbr2_sink_that_takes_pattern_3_equalizes_on_it`). Skylake Y's HDMI entry 6 (0x80006013, 0xC0) was checked against i915's source: the code was right, and the review's 0xC1 was not.

### Bugs found by third review

The third review found nothing wrong in the second round's fixes. It found one older bug and some small items; each has a test that failed first.

15. **An HBR3 sink, or an eDP 1.4 panel with a rate table, could get no mode at all.** `link_for` knew only the codes 0x06, 0x0A and 0x14, so MAX_LINK_RATE 0x1E (HBR3), or 0 (a panel listing its rates in SUPPORTED_LINK_RATES, DPCD 0x010), meant no rate.
   - Now a sink takes every rate here up to its code, so HBR3 includes HBR2 and below.
   - For a panel with a rate table, the rates it lists that the source makes (1.62, 2.7, 5.4 Gbps) are read. The chosen one is set by its index in LINK_RATE_SET (0x115), with LINK_BW_SET 0, as eDP 1.4 asks.
   - The simulated sinks check both ways of setting the rate (`an_hbr3_sink_and_an_edp_rate_table_get_the_rates_they_take`).
16. Small ones:
   - Pattern 3 is used only from DPCD 1.2.
   - init names the first Intel ISA bridge that is a PCH igfx knows, not just the first one.
   - igfx logs "not recognised (id ...)" separately from "not told".
   - A DDI_BUF_CTL read as all ones (a port whose power well is off) no longer sets the lane reversal.

## Tests

- `cargo test --release` in devices: 214 passed (203 before the review's fixes, 192 before this step). New:
  - `kms`: the virtio GPU's scanouts through the layer (two monitors side by side, one taken away, off and on again), its refusals with nothing sent, a refused scanout leaving the old layout;
  - `intel_display`: generations 11/12's HDMI mode set on Tiger Lake (Vol 12's disable and enable order and values), DisplayPort training at the PHY's own level on the transcoder's DP_TP_CTL, the sink that wants more swing, the Type-C and HDMI-clock refusals, the combo PLL's dividers for every clock; the core started again after a sleep (order and values, a 450 MHz part, a power controller that never answers, generation 12 refused with nothing written); an HDMI screen back after a sleep; a laptop's panel lit again (delays, power, VDD, the eDP transcoder, DDI A's lanes, the backlight; its PWM kept when it survived); a panel whose link fails switched off again.
  - The simulated engine now has a core (power well 1, PLL lock, data buffer, fuses, the power controller's mailbox), the panel sequencer, the combo PLLs and wells, Tiger Lake's transcoder DP_TP_STATUS; a sleep clears it; a panel's AUX answers only with VDD on.
- After the review: the simulated engine models pattern routing (Tiger Lake), the drive tables and lane reversal, idle-pattern timing, the wells' chain and fuses, T10, Cannon Point's registers; the virtio test device keeps what each scanout shows. 15 more hand mutants, each alone, all caught: clock recovery not stopping at the maximum swing, 80 tries on DPCD 1.4, Tiger Lake's routing written late, pipe C without well 4, no power gate 0 wait, HDMI's entry not written, no lane reversal, PP_DIVISOR written on Cannon Point, its PWM divided by 16, the VDD deadline ignored, divider 9 dropped, the virtio commit stopping at the first refusal, a framebuffer without its resource, a scanout past the device dropped, the VBT's version not checked for lane reversal.
- After the review's fixes, `make user64`, `make iso64` and the AArch64 build with no warnings, and the same 8 boots run again one at a time, all passed first time: `suspend64-test`, `screen64-test` (one output and two, restarts: "the screen as before"), `mode64-test`, `gui64-test`, `power64-test`, `boot64-test`, `quickboot64-test` (2.3 s to the shell, the host loaded by other lanes' boots), `aarch64-gui-test`.
- After the second review: `cargo test --release` in devices, 218 passed. 10 more hand mutants, each applied alone, all caught: the two reversed lane masks each as unreversed, the combo port ignoring the reversal, the firmware's reversal not read, Cannon Point's default pin as Sunrise Point's, the VBT's pins 3 and 4 not swapped, CMP-V taken for Cannon Point, KBP not known, no pattern 3, the TPS3 bit read from the wrong place. init's ISA bridge record and igfx's argument are built (`make iso64`, no warnings) but no boot reaches them: QEMU has no Intel graphics, and a real PC is the hand test. The 8 boots run again one at a time: `suspend64-test`, `mode64-test`, `power64-test`, `quickboot64-test` (1.8 s) and `aarch64-gui-test` passed first time; `screen64-test`, `gui64-test` and `boot64-test` failed once each, all before init ran, all in the kernel's own selftests under host load around 40 (a stall in `sched::Scheduler::pick_next_*` in the threads selftest, and a non-maskable interrupt that killed the "spin" selftest program in smp64-2) - the same kernel flake as in the first round, with the kernel unchanged - and passed when run again.
- Hand mutants, each applied alone, the devices tests run, the file restored (14, by a script outside the tree): caught 13 - nothing turned off first; the right edge off by one; the mode's size not checked; the asked swing counted (hangs); no prepare handshake; 675 MHz's voltage 2; VDD's force kept; the PWM always rewritten; one DPCLKA write; PDIV 5 coded as 2; the panel left on after a failure; a Type-C port taken; the eDP transcoder's clock written. Missed 1, equivalent (bug 4), the code removed.
- `make user64`, `make iso64`: no warnings.
- `tools/ready-check.py` found fuzz/Cargo.lock out of step since k217-kms-1 (devices took bochs and edid); brought in step here (`cargo metadata --offline`, 9 lines).
- Boots, one at a time in this worktree under the boot slots (KVM), all passed: `suspend64-test` (init's "the screen (1024x768) asked of bochs again" after each wake, the screen shown again), `screen64-test` (virtio-gpu through `devices::kms`: "the screen laid out again"), `mode64-test`, `gui64-test`, `power64-test`, `boot64-test`, `quickboot64-test` (1.7 s to the shell), `aarch64-gui-test`.
  - `power64-test` and `boot64-test` each failed once, the same way, while the host ran other lanes' boots and builds (load around 26): the kernel's own thread selftest took a non-maskable interrupt in thread "churn" (`sched::Scheduler::requeue`), before any user program ran. This branch changes no kernel code, and the same crash is in another worktree's smp64-2 log (TheTaaJ-mips, on the k45-2 kernel). Both passed when run again. Left for the kernel's owners: a watchdog NMI under host load, or a real stall in `requeue`.

## Not done

- **Generations 11 and 12 after a sleep.** Their core start calibrates the combo PHYs first (procmon values per voltage and process, read from fuses) and has a CDCLK PLL of its own; not written. igfx says so and keeps what the firmware left (at boot, its screen); after a wake such a desktop's screen stays dark (the hand test asks to say so).
- **Generation 9's iboost** (the tables' third column, DISPIO_CR_TX_BMU_CR0 at 0x6C00C) is not written. At a boot the firmware's stays. After a sleep the register's reset value is not known here, so the entries i915 boosts (bit 31 in their first word) may drive weaker than Intel meant. PCH_RAWCLK_FREQ is left as the firmware set it. The PCH is guessed from the graphics' id when init has not named one (no Intel ISA bridge found).
- **The VBT's panel type 255 and the OpRegion's override**: the panel type is read from block 40 only; a table whose type is 255 (ask the OpRegion's mailbox) or that the OpRegion overrides gets the ordinary eDP tables.
- **The firmware's lane reversal after a sleep**: igfx is started again after a wake and reads DDI_BUF_CTL's reversal as cleared, so only the VBT's word remains.
- **Ice Point's Type-C VBT pins** (a VBT's 4 and up meaning pins 9 and up, i915's icp_ddc_pin_map) are not mapped: a VBT pin is taken as it is on generations 11-12, and their Type-C ports are refused anyway. DDI_BUF_CTL is read at probe on every port, a Type-C one before its power well; an all-ones read is ignored.
- **eDP's intermediate link rates** (2.16, 2.43, 3.24, 4.32 Gbps) from a panel's table are not made: only the table's RBR, HBR and HBR2.
- **Training pattern 4** (DP 1.4, used by i915 on generations 10 and later when the sink takes it) is not sent: pattern 3 or 2.
- **Generations 11-12's Type-C ports, their eDP, and their combo PHY's swing tables** (PORT_TX_DW2/4/5/7): a sink needing more than the PHY's own level does not train.
- **Taking a firmware-lit Type-C screen off** (generations 11-12, to show another port): `combo_disable` turns off its transcoder, DDI buffer and training, but not its Type-C PHY or PLL (not written), which stay as the firmware left them.
- **A lit panel's mode changes**, the panel's own delays and backlight values from the VBT (block 27/43; the eDP specification's longest delays and 200 Hz are used when the sleep cleared them), backlight brightness.
- **eDP on a pipe other than A**, DDI E when DDI A takes four lanes, eDP 1.4's intermediate link rates.
- **Two screens; flips** used by the display service; `gpu` offering its monitor's modes on "screen.mode" (the backend can list them, `set_modes`, but `gpu` serves no mode request).
- **Real hardware**: none of the Intel code has run on a display engine (QEMU has none). The hand tests, with what each would show, are in docs/milestones/real-pc-list.md, Milestone 8: (5) suspend and wake, (6) a mode change on generation 11/12.

## The goals

The screen a user had before closing the lid comes back after opening it, on the Intel graphics most PCs of 2015-2021 have. Every display driver - bochs, virtio-gpu, Intel - goes through one checked, all-or-nothing interface. Nothing is written that the check has not passed, and what the driver cannot do it says, in a sentence, before touching anything.

## Testing note

Automated: `make suspend64-test` (the screen asked of the running screen driver after the wake - bochs in QEMU - and shown), `make screen64-test` (virtio-gpu through `devices::kms`: one output and two, Ctrl+Alt+P's layout, restarts), `make mode64-test`, `make gui64-test`, `make power64-test`, `make boot64-test`, `make quickboot64-test`, `make aarch64-gui-test` (virtio-gpu on AArch64); `cd devices && cargo test --release` (the simulated Intel display engine: sleep, panel, generations 11/12; the virtio GPU backend).

By hand, on a real PC with Intel graphics of 2015-2021: docs/milestones/real-pc-list.md, Milestone 8 ("Intel's built-in graphics"), items (5) and (6) for this step.

Reviewed (third review fixes): the diff read again before committing - LINK_RATE_SET only for a sink with a table, a chosen rate not in its table refused rather than guessed, the all-ones guard, init's change confined to the ISA bridge test. Tests: `cargo test --release` in devices, 219 passed; 5 more hand mutants, all caught (codes past HBR2 not taken, no rate table, the rate set by code to a table's sink, pattern 3 below DPCD 1.2, an all-ones read taken). `make iso64`: no warnings. Boots, one at a time: `quickboot64-test` (2.1 s), `gui64-test`, `boot64-test`, all passed first time.

Reviewed (second review fixes): each item checked against i915's source (intel_combo_phy.c, intel_combo_phy_regs.h, intel_pch.c, intel_gmbus.c, intel_bios.c, intel_ddi_buf_trans.c, intel_dp_link_training.c, drm_dp.h) before writing it; the diff read again - igfx's startup handles shifted only when the arguments' channel is there, init's channel closed on every path, the grants still within GRANTS_MAX, no new abi number and no .service change.

Reviewed (review fixes): an independent review's list checked item by item against Linux's i915 (intel_dp_link_training.c, intel_ddi_buf_trans.c, intel_display_power_map.c, intel_pps.c, intel_backlight.c, intel_pch.c, intel_bios.c) and the PRM; the diff read again before committing - every new register write modelled in the simulation, `gpu.shown`/`gpu.scanouts` updated on every path, no field added to `Gpu` and nothing in `flushes_loop`, no allocation in gpu.rs.

Reviewed: the whole diff read as a reviewer before committing - error paths (every failed enable releases what it turned on; a refused scanout restores the old layout), bounds (scanout numbers clamped to 16, rectangles checked against the resource with u64 arithmetic, the monitor arrays capped at 4), read-only bits never written back, no new capability (igfx still gets only its device and OpRegion; no abi number), no debug output left. Found: bugs 2-4 above, fixed.
