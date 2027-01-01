# intel-followup-1: the review's three follow-ups on coverage-floors-2's display code - a failed enable lets go the PLL it chose, Ice Lake's DDI A on the eDP transcoder, the WRPLL's limits strict as i915's

## Why

The review of coverage-floors-2 (d65e0a6ef) left three points in the Intel display driver (devices/src/intel_display, K217):

1. `release`, after a failed generation 9 enable, worked out which PLL to turn off from DPLL_CTRL2. When the port's clock was still on a PLL from before (k), but the enable had chosen another free one (j) and failed before step 3, it turned k off and left j running.
2. Generations 11 and 12 ran DDI A from the pipe's own transcoder. Linux's i915 runs port A from TRANSCODER_EDP on every part that has one, and Ice Lake has one.
3. The WRPLL took a DCO exactly at its limits (`<=`). i915 takes only those strictly inside them.

Before starting: no other branch carries this work. `git branch -r` has no intel-followup branch. The only other Intel display branch, `origin/gfx-intel-1`, is merged in main. coverage-floors-2 is not merged yet, so this branch is built on it: `origin/coverage-floors-2`, d65e0a6ef. The K217 row (docs/items/era-15.md) lists no step for these.

## Bugs

### 1. A failed generation 9 enable turned off the port's old PLL and left the one it chose running

- **Evidence**: `release` chose its PLL from DPLL_CTRL2. If the port's clock was on and software-selected, it took the port's selected PLL; otherwise it took `free_pll`'s answer again. Take DDI C's clock left on PLL 3 with no transcoder (a firmware's leftover). A new screen on DDI C takes PLL 1, freed by the old screen. If PLL 1 does not lock, `release` sees DDI C's clock on PLL 3 and turns PLL 3 off. PLL 1 stays enabled and unused. The new test fails at d65e0a6ef: PLL 3 is written off.
- **Cause**: `release` guessed the enable's choice from the registers. At the point where the enable stopped, the port's old selection still stood.
- **Fix**: `enable_steps` sets `chosen` to the PLL as soon as it takes one, and `enable` passes that to `release`: `Some(id)` turns off that PLL if no other port uses it, and `None` means the enable failed before choosing, so no PLL is touched. Generations 11-12 had the same guess in `combo_release`, which turned off the port's current combo PLL through `combo_clock_off`, so they get the same change. `combo_enable_steps` sets `chosen`. `combo_release` gates the port's clock and turns off only the chosen PLL, if no other port uses it.
- **Proof**:
  - `engine_failures::a_failed_enable_lets_go_the_pll_it_chose_not_the_ports_old_one`: the case above. PLL 1's enable writes are off, on, off, on: the old screen's disable, the try, the release, then the old screen set again. PLL 3 is never written and stays enabled.
  - `engine_failures::a_failed_combo_enable_lets_go_the_pll_it_chose_not_the_ports_old_one`: the Tiger Lake version. DDI C's clock is left on combo PLL 1, the DisplayPort screen takes PLL 0, and PLL 0 does not lock the first time. PLL 0 is turned off after its try, PLL 1 is never written, and DDI C's clock is gated.
  - Both tests fail with the old mod.rs and combo.rs put back, and pass with the fix.

### 2. Ice Lake ran DDI A from the pipe's transcoder, not the eDP transcoder

- **Evidence**: `combo_enable_steps` and `combo_release` used `Transcoder::for_pipe(pipe)` for every port. i915 v6.6, intel_ddi.c, `intel_ddi_connector_get_hw_state` reads the port back the same way its compute_config sets it: `if (HAS_TRANSCODER(dev_priv, TRANSCODER_EDP) && port == PORT_A) cpu_transcoder = TRANSCODER_EDP;`. In intel_display_device.c, Ice Lake's `cpu_transcoder_mask` includes `BIT(TRANSCODER_EDP)`. Tiger Lake's (XE_D_DISPLAY) has A, B, C, D, DSI 0 and DSI 1, and no EDP. A DisplayPort socket on Ice Lake's DDI A was lit through transcoder A, which i915 never does. Our own `read_state` and `transcoder_of` already read Ice Lake's eDP transcoder, and `Generation::transcoders` already listed it for Ice Lake. Only the enable side did not use it.
- **Fix**: `combo_transcoder(port, pipe)`: on Ice Lake, DDI A uses `Transcoder::Edp`; on Tiger Lake, and for every other port, the pipe's own transcoder is used. `combo_enable_steps` and `combo_release` use it. TRANS_DDI_FUNC_CTL gets the eDP input field for the pipe (pipe A 0, which is i915's EDP_INPUT_A_ON without a forced panel fitter; B 5; C 6). That field is now one function, `edp_input`, shared with generation 9's `enable_steps`. TRANS_CLK_SEL is not written for the eDP transcoder, which has none (`regs::trans_clk_sel` gives None). Ice Lake's eDP panel is still refused by `check` ("keeps the firmware's mode"), so the change reaches DisplayPort and HDMI sockets on DDI A.
- **Proof**:
  - `port_failures::an_ice_lake_displayport_link_trains_on_the_ports_own_dp_tp_ctl` now asserts the eDP transcoder: one enabled TRANS_DDI_FUNC_CTL write with input 0, the eDP transcoder running, and transcoder A only let go by the old HDMI screen.
  - New `port_failures::ice_lakes_ddi_a_runs_from_the_edp_transcoder_tiger_lakes_from_the_pipes`:
    - Ice Lake's DDI A on pipe B gets input 5, and `read_state` reads it back on pipe B. Changing back to HDMI turns the eDP transcoder off and zeroes its function.
    - A link that does not train on Ice Lake's DDI A lets the eDP transcoder go, and the old screen comes back on transcoder A.
    - Tiger Lake's DDI A runs from transcoder A, and the eDP transcoder's registers are never written.

### 3. The WRPLL took a DCO exactly 1% above or 6% below its central frequency

- **Evidence**: `Wrpll::for_hdmi` accepted `deviation <= allowed`. i915 v6.6 `skl_wrpll_try_divider` has `deviation < SKL_DCO_MAX_PDEVIATION` (100) and `deviation < SKL_DCO_MAX_NDEVIATION` (600), both strict, with the same 0.01% units (`div64_u64(10000 * abs_diff(dco_freq, central_freq), central_freq)`). A sweep of every kHz from 20 MHz to 600 MHz, with the same table, finds 496 clocks between 25 and 300 MHz whose choice changes. For example, 25.972 MHz took P 70 at exactly +1.00% from 9000 MHz, and 197.38 MHz took P 8 at exactly -6.00% from 8400 MHz. Above 300 MHz (refused by `check` on generation 9 anyway), 323.2 MHz was accepted at exactly +1.00% and is now refused.
- **Fix**: `deviation < allowed`. The limits' comment now says strict, as i915.
- **Proof**: `hdmis_clock_is_made_by_the_wrpll` adds three checks:
  - 25.972 MHz takes P 64 under 8400 MHz;
  - 197.38 MHz takes P 9 under 9000 MHz (an odd divider, since no even one fits strictly);
  - 323.2 MHz has no setting.
  The test's sweep of 25-300 MHz still finds a setting for every clock.

## Tests

On TheJat-WSL, 2026-12-26, cargo under `systemd-run --user --scope -p MemoryMax=3G`:

- **`cd devices && cargo test --release`: 312 passed**: 309 before, plus the three new tests; one test was changed (item 2).
- **`python3 tools/coverage.py devices`**: devices 100.0% of 5308 lines (floor 100), "every crate at or above its floor".
- **Hand mutations**, each applied alone, then put back. 10 of 12 were caught:
  - `release`'s and `combo_release`'s other-port check flipped, or dropped from `release`;
  - `*chosen = Some(id)` removed (gen 9; combo);
  - `combo_transcoder` without its Tiger Lake test, or without its port test;
  - the eDP input dropped from combo's TRANS_DDI_FUNC_CTL;
  - combo's release not gating the port's clock;
  - `<` back to `<=`;
  - pipe B's eDP input 0;
  - `combo_release` on the pipe's transcoder.
  
  Two survived: dropping the other-port check from `release`, and the same in `combo_release`. These are equivalent mutants. The chosen PLL was free of other ports when chosen, and nothing between the choice and the release selects it for another port: one screen is set at a time, and only this enable writes DPLL_CTRL2 or DPCLKA_CFGCR0. The check stays as a guard so that the release can never turn off another port's PLL.
- **`make quickboot64-test`**: passed (the shell in 1.239 s).
- **`make screen64-test`**: passed.
- The Intel display paths run only on Intel hardware, so no boot here reaches them. The boots show the rest of the devices crate and the kms layer still work.

Reviewed: the whole diff read as a reviewer would. Checked:
- every path out of `enable_steps` and `combo_enable_steps` after the PLL choice has `chosen` set, so the release sees it. Every path before the choice leaves it None.
- `combo_release` no longer turns off the PLL of a port whose clock was on before the enable. That PLL keeps running, as it was before the enable.
- the eDP transcoder's TRANS_CLK_SEL is still never written.
- `combo_disable` already used `transcoder_of`, which reads Ice Lake's eDP transcoder, so disable and enable agree.
- Tiger Lake's paths are unchanged.

Found nothing to fix.

## The goals

- Reliable: a failed mode set gives back exactly what it took, and Ice Lake's DDI A and the WRPLL's limits now match the reference driver.

## Testing note

```
cd devices && cargo test --release
python3 tools/coverage.py devices
make quickboot64-test
make screen64-test
```

`cargo test` ends with 312 passed. coverage prints `devices 100.0%` and `every crate at or above its floor`. quickboot64-test and screen64-test both end in a pass.
