# k217-kms-2: the screen back after a sleep, virtio-gpu on the common layer, and Intel's generations 11 and 12

*Journal entry · TheJat-WSL, 2026-12-25. K217, step 2 of the graphics cards' drivers (handed over by MaK-WSL, mail 583; claimed as k217-kms-2), on k217-kms-1. TheTaaJ: devices/src/kms/{mod,virtio_gpu,tests}.rs, devices/src/intel_display/{mod,regs,aux,pll,bringup,panel,combo,tests}.rs, user/src/bin/{gpu,igfx,init}.rs, fuzz/Cargo.lock, K217's row, docs/milestones/real-pc-list.md. No kernel change (the kernel stays at k217-kms-1's 4b3ce63a).*

## Before starting

- **The row** (docs/items/era-15.md, K217) lists k217-kms-1 as built and unmerged, and leaves "a resume path", "generations 11/12's PLLs and PHYs" and "virtio-gpu modes".
- **The journals:** 1073-1074 (edid-1, edid-2), 1302-1304 (k217-cta-1, k217-modes-1, k217-displayid-1, merged) and NNN-k217-kms-1 (MaK-WSL, unmerged). k217-kms-1's "Not verified" ends with the resume: after a wake init asks only bochs for the screen again, and on a real PC "this needs igfx's own resume path". It also says virtio-gpu "was not moved", left "for the step that gives `gpu` modes".
- **The branches:** origin/k217-kms-1 is not in origin/main (2 commits past it; its kernel 4b3ce63a is 2 past TheKernel's main). This branch starts from it in both repos; origin/main merged in both (already up to date: k217-kms-1 sits on night-r5-1, main's tip).
- **Other lanes:** MaK-WSL's k229-compose-1 (and k229-blend-1, not pushed) change user/src/bin/gpu.rs's struct, `start`, `hello` and `flushes_loop`, and init.rs near `launch_gpu`. This branch touches none of those: in gpu.rs only `main`'s scanout step, `screen_power`, `relayout` and `several`; in init.rs only `ask_screen_back` and its call. No field added to `Gpu` (k229 changes its constructor line), no `extern crate alloc` (k229 adds one).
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

### virtio-gpu on `devices::kms`

`devices::kms::virtio_gpu::VirtioGpu`: one connector (virtual, any size, its monitor's sizes listed when known), one encoder, one CRTC and one plane per scanout, each wired only to its own. A framebuffer is a rectangle of the screen's resource: its address is the byte offset of the rectangle's corner (y × pitch + x × 4), its pitch the resource's row. The backend's check refuses a rectangle outside the resource, another pitch, or a mode not the rectangle's size; the commit is one SET_SCANOUT per scanout that changed, those going off first (resource 0, an empty rectangle), through the driver's own `Scanouts::set_scanout`. The backend holds no queue and writes no memory, so it is host-tested.

`gpu` now sets scanouts only through `set_scanouts` (a `Kms` over `VirtioGpu<&mut Gpu>`, from what `gpu.shown` says to what is wanted): the single screen at start, `several`'s side-by-side layout, `relayout`'s off-then-on, and `screen_power`'s off and on. If the device refuses a scanout, `Kms::apply` sets the old layout again, where before the loop stopped with the earlier scanouts set. `relayout` also turns off the scanouts `gpu.shown` names: before, it turned off scanouts 0 to n-1, the wrong ones after `several` left a gap (scanouts 0 and 2 enabled). The resources stay `gpu`'s own, made and freed around each apply as before; no field was added to `Gpu`.

### Generations 11 and 12: the combo PHY ports

`combo.rs`, from Ice Lake's and Tiger Lake's Vol 2c and Vol 12, for the ports with a combo PHY (Ice Lake's DDI A-B, Tiger Lake's A-C):

- **the PLL** (DPLL0 or DPLL1, one no other port uses): its power on first, then DPLL_CFGCR0 (the DCO in reference clocks: integer and a 15-bit fraction) and DPLL_CFGCR1 (P, Q, K, the central frequency), then on and locked. `pll::Combo` makes HDMI's by the PRM's search (the divider whose DCO, 5 × the pixel clock × the divider, is within 7998-10000 MHz and nearest 8999), and DisplayPort's from an 8100 MHz DCO (RBR divider 10, HBR 6, HBR2 3). The reference is read from DSSM (24, 19.2, or 38.4 halved).
- **the port's clock**: DPCLKA_CFGCR0, the PLL chosen and then, in a second write, the clock let on.
- **power**: the port's I/O well and, for DisplayPort, its AUX well (also requested in the probe, before AUX is used); well 3 for pipes B and C.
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

## Tests

- `cargo test --release` in devices: 203 passed (192 before). New:
  - `kms`: the virtio GPU's scanouts through the layer (two monitors side by side, one taken away, off and on again), its refusals with nothing sent, a refused scanout leaving the old layout;
  - `intel_display`: generations 11/12's HDMI mode set on Tiger Lake (Vol 12's disable and enable order and values), DisplayPort training at the PHY's own level on the transcoder's DP_TP_CTL, the sink that wants more swing, the Type-C and HDMI-clock refusals, the combo PLL's dividers for every clock; the core started again after a sleep (order and values, a 450 MHz part, a power controller that never answers, generation 12 refused with nothing written); an HDMI screen back after a sleep; a laptop's panel lit again (delays, power, VDD, the eDP transcoder, DDI A's lanes, the backlight; its PWM kept when it survived); a panel whose link fails switched off again.
  - The simulated engine now has a core (power well 1, PLL lock, data buffer, fuses, the power controller's mailbox), the panel sequencer, the combo PLLs and wells, Tiger Lake's transcoder DP_TP_STATUS; a sleep clears it; a panel's AUX answers only with VDD on.
- Hand mutants, each applied alone, the devices tests run, the file restored (14, by a script outside the tree): caught 13 - nothing turned off first; the right edge off by one; the mode's size not checked; the asked swing counted (hangs); no prepare handshake; 675 MHz's voltage 2; VDD's force kept; the PWM always rewritten; one DPCLKA write; PDIV 5 coded as 2; the panel left on after a failure; a Type-C port taken; the eDP transcoder's clock written. Missed 1, equivalent (bug 4), the code removed.
- `make user64`, `make iso64`: no warnings.
- `tools/ready-check.py` found fuzz/Cargo.lock out of step since k217-kms-1 (devices took bochs and edid); brought in step here (`cargo metadata --offline`, 9 lines).
- Boots, one at a time in this worktree under the boot slots (KVM), all passed: `suspend64-test` (init's "the screen (1024x768) asked of bochs again" after each wake, the screen shown again), `screen64-test` (virtio-gpu through `devices::kms`: "the screen laid out again"), `mode64-test`, `gui64-test`, `power64-test`, `boot64-test`, `quickboot64-test` (1.7 s to the shell), `aarch64-gui-test`.
  - `power64-test` and `boot64-test` each failed once, the same way, while the host ran other lanes' boots and builds (load around 26): the kernel's own thread selftest took a non-maskable interrupt in thread "churn" (`sched::Scheduler::requeue`), before any user program ran. This branch changes no kernel code, and the same crash is in another worktree's smp64-2 log (TheTaaJ-mips, on the k45-2 kernel). Both passed when run again. Left for the kernel's owners: a watchdog NMI under host load, or a real stall in `requeue`.

## Not done

- **Generations 11 and 12 after a sleep.** Their core start calibrates the combo PHYs first (procmon values per voltage and process, read from fuses) and has a CDCLK PLL of its own; not written. `start_core` refuses with that reason, and such a desktop's screen stays dark after a wake (the hand test asks to say so).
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

Reviewed: the whole diff read as a reviewer before committing - error paths (every failed enable releases what it turned on; a refused scanout restores the old layout), bounds (scanout numbers clamped to 16, rectangles checked against the resource with u64 arithmetic, the monitor arrays capped at 4), read-only bits never written back, no new capability (igfx still gets only its device and OpRegion; no abi number), no debug output left. Found: bugs 2-4 above, fixed.
