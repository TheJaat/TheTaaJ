# desktop-k232-2: a monitor's default scale from its real dpi

*Journal entry · MaK-WSL/desktop, 2026-12-25. On `desktop-k232-1` (ca79ac116). K232's "the EDID default", the design note's question 2 for the user (`docs/design/k232-screens.md`, entry 1146). The `edid` crate (`Edid::size_mm`); `gui::screen` (`Physical`, `dpi`, `auto_scale`, `DPI_DOUBLED`, `DPI_TRIPLED`, `DPI_MOST`, `DESK_LEAST`, `ASPECT_SLACK`, `Layout::with_physical`, `Layout::measured`, `Monitor::physical`, `Output`, `OUTPUTS_NOW`, `OUTPUT_SIZE`); the GPU's driver (`user/src/bin/gpu.rs`: `tell_outputs` reads each output's EDID again, and is sent after Hello's answer too); the display (`user/src/bin/display.rs`: `physical_told`, `outputs_told`, `say_scales`); `idl/gpu.idl`'s Outputs (its bytes: no layout in `abi.lock` changed); TheKernel's `monitors-test.sh`, `screen-test.sh`, `compose-bench.sh`; K232's row, the design note.*

## Why

The user's decision, 2026-12-25, on the design note's question 2 ("the default scale from the monitor's inches rather than from pixels alone: right?"): **use the EDID's physical size; about 2x above ~170 dpi, 1x below; 1x when the EDID gives no size; `display scale` set by hand still overrides it, per monitor.**

Until this step a monitor's scale, when not chosen by hand, came from its pixels alone (`gui::screen::scale`, K124): 2560x1440 and more doubled. That doubles a 27-inch 2560x1440 monitor (109 dpi), whose text is already the size of a 24-inch 1080p's, and leaves a 13-inch 1920x1200 laptop at 1 - and a 27-inch 4K (163 dpi) is doubled to a 1920x1080 desktop that looks enormous. desktop-k232-1 left it, because QEMU's EDID always says 100 dpi: a dpi rule would make screen64-test's 2560x1440 panel scale 1, not 2.

## The rule

`gui::screen::auto_scale(width, height, physical)`, for a monitor whose scale is not chosen by hand:

| What is known of its size | Scale |
|---|---|
| Its EDID's size in mm, and it fits the pixels: **dpi < 170** | **1** |
| **170 <= dpi < 300** | **2** |
| **dpi >= 300** | **3** |
| ...but never a scale that makes its part of the desktop smaller than **1024x600** | that scale lowered |
| Its EDID gives no size (a projector, 0 x 0; EDID 1.4's aspect-ratio form), or one that does not fit its pixels, or it has no EDID | **1** |
| Nothing told at all (the firmware's screen, the standard VGA, an output the driver did not say) | the size rule, as before (2560x1440 and up doubled) |

- **The dpi:** the mean of across and down, `pixels * 25.4 / mm`, rounded (`dpi`). The pixels are the output's mode as shown, so a 1920x1080 mode on a 4K 27-inch panel is 81 dpi, as it looks.
- **170 and 300:** 170 is the user's. Both steps are where a screen is equally far, in ratio, from a desktop of about 120 dpi on either side of the step: 120 x sqrt(1 x 2) = 170, 120 x sqrt(2 x 3) = 294, so **3x exists, from 300**. A 14-inch 4K laptop (315 dpi) is then 105 dpi a desktop pixel at 3 (157 at 2: the farther); a 15.6-inch 4K (282) and a 13.3-inch 2560x1600 (227) stay at 2. Integer scales only, as desktop-k232-1 supports (`MAX` 3).
- **The floor, 1024x600:** a 10-inch 1920x1200 tablet is 224 dpi, but at 2 its desktop would be 960x600 - less than the terminal and a window beside it. It stays at 1. 3 needs 3072x1800 or more. A scale chosen by hand may still go below.
- **Sizes that are not sizes** (`edid::Edid::size_mm`, then `dpi`):
  - **0** in the base block (both bytes): EDID 1.3's "undefined, e.g. a projector", 1.4's "no fixed size" - none, whatever the timing says (a projector's picture is as big as the wall). One byte 0 is 1.4's aspect ratio: none.
  - **The timing's mm and the base block's cm**: the timing's mm are finer (597 x 336 for "60 x 34" cm) and taken when the two agree to 10 mm or a tenth; otherwise the base block's, the field that is only the screen's size - this covers the timing's "mm" written in cm (Linux's `EDID_QUIRK_DETAILED_IN_CM`) and a timing's size that is another picture's (`DETAILED_USE_MAXIMUM_SIZE`).
  - **Tiny values** (16 x 9 "mm", an aspect ratio where the mm go; 1 x 1 cm) give thousands of dpi: more than **600** (`DPI_MOST`; phones are 400-570) is no screen's - none, so 1.
  - **Huge values** (a TV's "160 x 90 cm") give a low dpi: 1, which is right for a television across a room.
  - **Aspect mismatch:** the size's aspect more than **a quarter** off the pixels' (`ASPECT_SLACK` 25 %) - a 4:3 mode that does not fill a 16:9 panel, or a size that is not this screen's - none, so 1. A size given for the panel's own way up, shown on its side (portrait), is tried turned a quarter first.
- **By hand wins, per output:** `display scale 1|2|3 OUTPUT` (desktop-k232-1) is kept per output as before; `display scale auto OUTPUT` gives it back to the dpi. The display's log says which: `[display] output 0: 2560x1440, 650x365 mm, 100 dpi: scale 2, chosen by hand (its own 1)`.

## Design

### The size, from the EDID to the display

- **The driver** (`gpu`): `tell_outputs` asks GET_DISPLAY_INFO and now, for each enabled output, GET_EDID again (a monitor plugged in is another monitor) and puts `Edid::size_mm` in the Outputs message: each output 13 bytes, not 9 - its flag, width and height as before, then its width and height in mm as u16s (0 x 0: no EDID, or none that says). Only the message's bytes changed (`outputs: bytes` in `idl/gpu.idl`); no layout in `abi.lock`. The GET_EDID answer area overlaps the batches' answer slots, so it is asked between batches only - in the flush loop, as GET_DISPLAY_INFO already was.
- **Sent twice over:** kind 2 (`OUTPUTS`) when virtio-gpu says the display changed, as before; and new, kind 3 (`OUTPUTS_NOW`), once after the answer to the display's Hello - at every display start and every driver restart. For kind 3 the display takes **only the sizes in mm**, never a new layout: an output it turned on itself (Ctrl+Alt+P) QEMU still says has no monitor, and laying the desktop out by that would take the user's second monitor away at every display restart.
- **The display** keeps `physical_told` (each output's `Physical`: Unknown, NoSize, Mm), sets it from each Outputs message (the enabled outputs in order, as their layout is), and chooses the scales again (`Layout::measured`); if the layout changes it is used (`use_layout`: windows rehomed, each window's scale chosen again). Each monitor's scale is said with why.
- **`gui::screen::Layout`**: each `Monitor` keeps its `physical`, so `rescaled` (a scale by hand changed) keeps the sizes; `with_physical` is `with_scales` with the sizes.
- **Before the driver answers**, the display lays out as before by the size rule (its first line, `a screen of many pixels`, is unchanged); the dpi's layout follows a moment later. The terminal still sizes itself by the size rule (`gui::screen::desktop`, `term.rs`): on a 2560x1440 panel that is now at 1 it places its window for 1280x720 - smaller than the desktop, not wrong.

### Booting the dpi in QEMU

QEMU's EDID for virtio-gpu says 100 dpi unless its display front end tells it the monitor's mm (`qemu_edid_info`'s `width_mm`, `height_mm`, from `dpy_set_ui_info`). Its GTK window does from the host's monitor, which a test has none of; VNC's SetDesktopSize carries no mm. **`-display dbus` does:** `org.qemu.Display1.Console.SetUIInfo(width_mm, height_mm, x, y, width, height)`. Tried on a bare QEMU 10.2.1 first (`-display dbus,addr=unix:path=...` on a private `dbus-daemon`, then `gdbus call ... SetUIInfo 597 336 0 0 2560 1440`: answered `()`).

So `monitors-test.sh` runs QEMU with `-display dbus` on a bus of its own (a `dbus-daemon` on a socket beside the log, its config written there, killed at the end), and a watcher gives output 0 a 13.3-inch panel's 294x165 mm as soon as QEMU is on the bus. Whether that lands before the driver starts (the first EDID has the mm) or after (a display event: the driver reads the EDID again, `OUTPUTS` with the same sizes, the display re-measures), the panel ends at 221 dpi, scale 2, and the test waits for that line before it types. Without dbus (QEMU built without `ui-dbus`, or no `dbus-daemon`/`gdbus`) the test doubles the panel by hand and says so: the rest of the test is the same.

`screen-test.sh`'s two-monitor boot now checks the other side - QEMU's 100 dpi, `650x365 mm, 100 dpi: scale 1` - then doubles it by hand (`display scale 2 0`) and goes on as before. `compose-bench.sh`'s `gpu-2560` boot doubles by hand too, so its numbers stay comparable with earlier runs' (its `vga-2560` boot is the standard VGA, which tells no size: the size rule, doubled as before).

## Bugs

### 1. Four hand mutations of the rule were not caught

- **Evidence:** the first round of 32 mutations (the script, `cargo test` of `edid` and `gui` each time): `DPI_MOST` 600 -> 601, a hand-chosen 3 lost (`s @ 1..=MAX` -> `1..=2`), `size_mm`'s 10 mm -> 9 mm, and its `w != 0 && h != 0` -> `||` all passed.
- **Cause:** the tests had no dpi of exactly 601; no scale of 3 chosen by hand (desktop-k232-1's tests chose 1 and 2 only); the 10 mm bound was only tried on a 100 mm side, where 10 mm and a tenth are the same; and a timing with one side 0 was only tried where 0 is far from the base block's size - with `||` it then fails `agrees` anyway. The fourth is real only on a 1 cm screen: `(0, 10)` mm against 10 x 10 mm agrees within 10 mm, and `||` took a size with a side of 0.
- **Fix:** tests for each: 3000x1500 at 122x66 mm (601 dpi: none); 3 chosen on output 0; 50 mm sides (60 agrees, 61 does not); 1 x 1 cm with a timing of 0 x 10 mm (the base block's 10 x 10).
- **Proof:** the four run again: all caught; the whole 32 then all caught.

### 2. monitors64-test's first boot: QEMU could not use the test's own D-Bus

- **Evidence:** `qemu-system-x86_64: failed to connect to DBus: Timeout was reached`, three times (qemu-boot.sh starts QEMU again when it ends in the firmware), then `FAIL: the 2560x1440 output was not doubled`; the watcher's `gdbus` said `Error connecting: The connection is closed`.
- **Cause:** the bus's policy. The script's config allowed `send_destination="*"` and `own="*"` but had no rule for receiving, so dbus-daemon took connections and delivered no reply - not even to the bus's own Hello: every client waited and timed out. The bare QEMU tried by hand before had a policy copied from Ubuntu's `session.conf`, whose `<allow eavesdrop="true"/>` also allows receiving; the script's was written shorter. Checked by hand on a bus of each config: `gdbus call ... ListNames` timed out on the script's, answered on one with `<allow receive_sender="*"/>` added.
- **Fix:** `<allow receive_sender="*"/>` in the policy; and before QEMU starts, `gdbus call ... org.freedesktop.DBus.GetId` on the bus (10 s at most): a bus that does not answer fails the test at once - "the test's own D-Bus does not answer" - instead of three QEMU starts.
- **Proof:** the second boot: QEMU on the bus, `SetUIInfo` answered `()`, the panel at 221 dpi, scale 2, the test passed.

### 3. monitors64-test's focus waits ran out: the focus is given at the press, `next:` counted from the release

- **Evidence:** TheJat-WSL's run of monitors64-test, on a branch on top of this one: four `qemu-boot: never saw "focus: window ..." after the last key` - the `next:focus:,window,N` waits after the clicks on the terminal (twice) and on calc's title bar.
- **Cause:** the display gives the focus at the button's press (`gui::desktop`: a button on a window raises it and focuses it), and logs `focus: window N` then. The script clicked with `!mouse_button,1 !mouse_button,0`, and qemu-boot.sh's `next:` counts only the log after the last event sent - the release, 0.2 s after the press. When the focus line came in those 0.2 s it was before the mark, and the wait ran its 10 s to the end. The same press/release issue as gui-test's panel step, fixed in gui64-stall-1 (TheKernel 951ae2c3).
- **Fix:** `monitors-test.sh` has `press`, `release` and `focus_click N` - press, `next:focus:,window,N`, then release - for the three clicks whose focus is waited for. The other clicks (fileman's row, the drags) wait with `see:` for lines no earlier step printed, or not at all.
- **Proof:** the fix's first boot (MaK-WSL, KVM): no `never saw "focus` line; `focus: window 1 "terminal"`, `focus: window 4 "calc"`, `focus: window 1 "terminal"` each after its press. That boot failed on Bug 4, the second on Bug 5; the third passed (Tests).

### 4. vnc-resize.py's line lost when the boot ended within its last second

- **Evidence:** the fix's first boot: `FAIL: the host's monitor was not resized through VNC: ` with `monitors64.log.resize` empty (0 bytes) - yet the log has `[gpu] the display's configuration changed: output 0 1920x1080 output 1 none` and `[display] 1 monitor(s): 1920x1080 at 0 (scale 1)`: the resize was asked and done.
- **Cause:** the watcher's subshell ends with `python3 -I vnc-resize.py ... > $LOG.resize`, and dash runs a subshell's last command in the subshell's own process (checked: `( true; sleep 5 ) & ps --pid $!` shows `sleep`). vnc-resize.py prints its line, then sleeps a second before closing the connection; the guest logs the new layout well within that second, the steps end - their last two waits never waited: `see~~:the,GPU's,outputs,changed` was satisfied by `[display] the GPU's outputs changed: 0 2560x1440 1 none`, said at the start when D-Bus gives output 0 its mm, and `see:1,monitor(s)` by the boot's first layout line (`see:` takes text anywhere in the log) - and the script's `kill $watcher` killed vnc-resize.py itself - its line still in Python's buffer, as stdout to a file is. A race between the guest's answer and that second: the earlier boots passed, this one lost it.
- **Fix:** `python3 -I -u` (the line written at once), with a comment; and the last two waits name the new size: `see~~:outputs,changed:,0,1920x1080`, `see:1,monitor(s):,1920x1080`.
- **Proof:** the third boot (Tests); the second failed first on Bug 5.

### 5. Every monitors64-test after the first in a tree failed: the watcher read the last boot's log

- **Evidence:** the fix's second boot: `qemu-boot: never saw "1 monitor(s): 1920x1080"`, then `FAIL: the host's monitor was not resized through VNC:` with vnc-resize.py's `FileNotFoundError` at `sock.connect(path)` - QEMU's VNC socket not there yet. The log has `[shell] ran "echo hotplug"` and nothing of a hot-plug after it.
- **Cause:** the watcher starts before qemu-boot.sh, which empties `$LOG` only when it begins. Until then `$LOG` was the previous boot's, which had `[shell] ran "echo hotplug"`: the watcher ran vnc-resize.py at once, before QEMU had made its socket, and the hot-plug never came. Only a tree's first monitors64-test has no old log - so desktop-k232-2's own passing boot (its first in its tree whose steps reached the hot-plug) did not show it.
- **Fix:** `rm -f ... "$LOG"` with the socket and the old answer, before the watcher starts.
- **Proof:** the third boot (Tests).

## Tests

On the host:

- `cd edid && cargo test`: 18 pass, 2 new - `the_screens_size_in_mm_from_the_timing_when_the_base_block_agrees` (QEMU's EDID at 100 dpi and with dbus' mm, made as `qemu_edid_generate` makes it, now with `width_mm`/`height_mm`; a 27-inch monitor's; the 10 mm and the tenth, both sides of each bound) and `a_size_that_is_wrong_is_the_base_blocks_or_none` (the timing in cm, another picture's, none, one side 0; a projector with and without a timing's size; 1.4's aspect ratio; no preferred timing).
- `cd gui && cargo test --release --lib`: 337 pass (332 before), 5 new in `screen::tests`: `real_monitors_scaled_by_their_dpi` - EDIDs made with their makers' published sizes (the base block's cm, the timing's mm and mode): **a 27-inch 1440p** (Dell U2719D, 597x336 mm: 109 dpi, 1), **a 27-inch 4K** (LG 27UL850, 597x336: 163, 1), **a 14-inch 4K laptop panel** (309x174: 315, 3), **a 24-inch 1080p** (Dell P2419H, 527x296: 93, 1), **a projector with 0 size** (Epson: none, 1), and a 24-inch 4K (185, 2), a 13.3-inch 2560x1600 (227, 2), a 15.6-inch 4K (283, 2), a 10.1-inch 1920x1200 tablet (224, but 1: the floor), a 13.3-inch 1080p (166, 1), a projector whose timing has a size (none, 1), a timing in cm (108, 1); `qemus_monitors_as_the_boots_give_them` (100 dpi: 1; 294x165 mm: 221, 2); `the_steps_are_at_170_and_300_dpi` (169/170, 299/300, the floor at 3072x1800 and 2048x1200, one pixel either side); `a_size_that_does_not_fit_the_pixels_is_no_size` (16x9 mm, 1x1 cm, 600 and 601/602 dpi, a 4:3 mode on a 16:9 size and the reverse, 25 % off taken and just past it not, a portrait panel, a side of 0, nothing known); `the_layout_keeps_each_monitors_size_and_a_hand_still_wins`. `the_drivers_outputs_travel_as_bytes` rewritten for 13 bytes and the two kinds.
- `cd protocols && cargo test`: passes. `make idl` then `make idl-check`: passes.
- **Mutations by hand,** each run against the tests and put back (a script, each mutation's crate's tests and, for `edid`, `gui`'s too): 32 - the two steps one up and one down, `DPI_MOST` one up and its bound, the aspect slack and its bound, no turned size, the dpi not rounded or across only, Unknown not the size rule, NoSize the size rule, a size that does not fit taken by the size rule, no 3x, the floor with `&&`, only for 3x, one taller, the layout ignoring the dpi, a hand of 3 lost, the layout and `rescaled` forgetting the size, one side 0 a size, another kind taken, the height in mm read from the width; in `size_mm` a projector sized by its timing, the tenth left out, the 10 mm one less, the bound excluded, one side agreeing enough, a timing with one side 0 taken, the base height from its width. **All 32 caught**; four were missed at first and are Bugs 1.
- `make user64`, `make user-aarch64`: no warnings.

Boots, one at a time under the test lock, on MaK-WSL (KVM for x86_64):

- `monitors64-test`: passed on its second boot (the first was Bugs 2, the test's bus). QEMU's `-display dbus` was given 294x165 mm just after the GPU's driver started: `[gpu] the display's configuration changed: output 0 2560x1440 output 1 none`, `[gpu] output 0's monitor is 294x165 mm`; then, after the display's Hello, `[gpu] the display's outputs now: output 0 2560x1440 output 1 none`, `[display] the GPU's outputs: 0 2560x1440 1 none`, **`[display] output 0: 2560x1440, 294x165 mm, 221 dpi: scale 2`**. Everything after as in desktop-k232-1: sharp told scale 2 and drawn sharp (its stripes one screen pixel wide), dragged to the second monitor at 1, the file dropped, `display scale 2 1` and its sharp picture, and the hot-plug - where the new monitor's EDID is read again: `[gpu] output 0's monitor is 487x274 mm`, **`[display] output 0: 1920x1080, 487x274 mm, 100 dpi: scale 1`**, sharp moved to output 0 at its scale 1.
- `screen64-test`: passed. The two-monitor boot: `[gpu] output 0's monitor is 650x365 mm`, **`[display] output 0: 2560x1440, 650x365 mm, 100 dpi: scale 1`** and `1 monitor(s): 2560x1440 at 0 (scale 1), one desktop 2560x1440`; then `display scale 2 0`: `[display] output 0: scale 2`, `2 monitor(s): 2560x1440 at 0 (scale 2), 1024x768 at 2560 (scale 1), one desktop 2304x768` as before. The one-output GPU boot: `output 0: 1280x800, 325x203 mm, 100 dpi: scale 1`, said again after each of the nine driver restarts (the new driver's Hello answered with its outputs), the layout unchanged.
- `gui64-test` (the standard VGA: nothing told, the size rule): failed once, passed on the next boot. The failed one stalled after the wallpaper steps - `[clock] CPU 0 had no tick for 450 ms`, the shell's last line `view /www/look/tile.png`, then `never saw "[counter] window" after the last key` and `FAIL: the display did not mark counter's button (K126)`: the host's load (the test lock's queue was a dozen boots long), and not this branch's code, which the standard VGA never reaches (no `Outputs` without the GPU's driver; its log has no `output 0:` line). The second boot passed whole.
- `monitors64-test` after Bugs 3-5's fixes (2026-12-26, branch `desktop-k232-2-fix`, KVM, one boot at a time under the lock): boot 1 failed on Bug 4, boot 2 on Bug 5, **boot 3 passed** - no `never saw "focus` line, `vnc-resize: asked for 1920x1080 (was 2560x1440)` in `monitors64.log.resize`, `[display] the GPU's outputs changed: 0 1920x1080 1 none`, `1 monitor(s): 1920x1080 at 0 (scale 1)`, and every check as before.
  - Seen, not fixed: each of the three boots said `never saw "animations ended" after the last key` for the wait after `display scale 2 1`. The display animates only a window's opening, minimising and restoring, none of which that step does, so the wait always runs its 10 s; the screen-dump after it is still right (its check passed). It costs 10 s, fails nothing.
  - A known weakness, not widened: the waits here are wall-clock. The D-Bus watcher tries `SetUIInfo` for about 30 s (300 tries, 0.1 s apart, plus gdbus's own time) and the hot-plug watcher waits 300 s; and this branch's qemu-boot.sh is older than gui64-stall-1's, whose silence timeouts are given again when QEMU's threads were kept waiting for a host CPU (run_delay). On a host starved enough to keep QEMU off the D-Bus for 30 s the test fails with "QEMU was not given the monitor's size over D-Bus". Making these waits starvation-aware belongs with gui64-stall-1's qemu-boot.sh once both are in one tree.
- Not run: `composebench64-test` (its `gpu-2560` boot now doubled by hand), `displayescape64-test`, `aarch64-gui-test` (the AArch64 machine's ramfb tells no size: the size rule, as before) - for the night test.

## Testing note

```
make monitors64-test     # the dpi booted: QEMU's -display dbus gives the panel 294x165 mm - 221 dpi, scale 2
make screen64-test       # QEMU's own 100 dpi: scale 1, then doubled by hand
make gui64-test
cd edid && cargo test
cd gui && cargo test --lib screen
make idl-check
```

`monitors64-test` needs QEMU's dbus display (`qemu-system-x86_64 -display help` lists `dbus`; Ubuntu's `ui-dbus.so` module) and `dbus-daemon` and `gdbus` on the host; without them it doubles the panel by hand and says `(no -display dbus here: ...)` - then the dpi path is not booted, only host-tested.

By hand: `make run64` with `-device virtio-gpu-pci,xres=2560,yres=1440` shows `[display] output 0: 2560x1440, 650x365 mm, 100 dpi: scale 1`; `display scale 2 0` doubles it, `display scale auto 0` gives it back. With `-display gtk` QEMU passes the host monitor's real mm: the guest's scale is then the host monitor's dpi.

## What is next

- The standard VGA (`bochs`) reads its EDID but tells the display nothing: it keeps the size rule. Telling it needs a channel from `bochs` to the display, which it does not have.
- The terminal's own desktop size (`term.rs`) is still the size rule's: to be told by the display (the design note's step 2).
- Each monitor's scale kept by its identity in the settings service (the design note, TheJat-WSL's keys).
