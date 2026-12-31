# High-DPI, several monitors, touch (K232): what exists, the options, a staged plan

*Design note · MaK-WSL, 2026-12-19, branch `k232-design-1` (on `mak-1222`, unmerged) · for TheJat-WSL's review before any code. The display, `gui`, `gfx`, `input`, the toolkit, the settings window and the drivers (`gpu`, `bochs`, `hid`, `usbhid`) are MaK-WSL's (the `desktop` and `devices` lanes). `idl/window.idl`, init's INFO message, the settings service's keys and `screen-test.sh` are TheJat-WSL's to agree. Nothing is built for this note. Guesses are marked **(guess)**.*

## The item, and what needs it

- **K232** (`docs/items/era-19.md`, `desktop` lane): "a scale per screen (sharp on 4K), the desktop across two or more monitors, touch screens and gestures (with K220's touchpads)".
- **M8** (`docs/milestones.md`): "a web browser runs on a desktop drawn by the GPU". The user's manual test names **two monitors**.
- **K229** (`docs/design/k229-gpu-screen.md`): its step 5 puts "scaled monitors" on the GPU, and its step 6 gives a window a GPU buffer. Both need to know a window's scale, which is this note's subject.
- **K235**, the browser: NetSurf's framebuffer front end draws everything itself into the window's pixels (`docs/browser.md`, entry 964). It gains nothing from high-DPI until the window protocol can tell it to draw at 2x.
- **K220** (touchpads, `devices`): the I2C-HID touchpad's fingers are read on the host (entry 628); its gestures should be `gui::gesture`'s, the touchscreen's.

## 1. What exists today

### The scale (K124, entry 227; `gui/src/screen.rs`)

- **Integer only, 1 to 3** (`gui::screen::MAX`, `gfx::SCALE_MAX`). Chosen **from the size alone**: 2560x1440 and up is 2, 5760x3240 and up is 3. The screen's inches are not used. Entry 227's limits say so: "a 2560x1440 monitor on a desk may want 1", and "fractional scales (1.5): not done - a font pixel cannot be 1.5 pixels and stay sharp".
- **Where it happens: at the very end.** The display lays the desktop out at the screen's size divided by the scale. It composes the windows, its own frames, panel and arrow into a back buffer that size. `Screen::present` then copies each monitor's part to the framebuffer with each pixel made a square (`gfx::Surface::copy_scaled_at`). **Programs know nothing of the scale**: a window's pixels are desktop pixels, enlarged. Text from TrueType (`ttf`, K117) is rasterised at desktop size and then doubled, so it is as blocky as the bitmap font.
- **The magnifier** (`display zoom 2|3`, entry 229) is the same copy at `scale * zoom`, on the **first monitor only** (display.rs, "The magnifier shows on the first monitor: K232").
- **The cost of the doubled present** (KVM, MaK-WSL): 2.9 ms of a 3.5 ms solid 2560x1440 frame (k229-measure-1, unmerged), then **0.9 ms** after k229-2 (unmerged) made it a row at a time; a whole solid 2560x1440 frame is now 1.8 ms (VGA), 2.5 ms (virtio GPU). The host model (`gfx/examples/compose_cost.rs`) puts a 3840x2160 frame at ~8.9 ms (k229-2's journal).

### Monitors (desktop-6, entry 408; edid-1, edid-2, unmerged)

- **Several monitors only on a virtio GPU.** The `gpu` driver makes **one resource** as wide as the outputs side by side and shows each scanout its rectangle. Its memory is `DMA_PIECES`, up to `SCREENS_PAGES_MAX` = 32 MiB (two 2560x1600 screens). The firmware's framebuffer and `bochs` are one monitor.
- **`gui::screen::Layout`**: at most `MONITORS_MAX` = 4 monitors, **left to right only, tops aligned**, each with its own scale and its column on one desktop (`desk_x`). `parts()` splits a desktop rectangle per monitor; `to_screen` maps a desktop point. Host-tested.
- **Which windows go where:** nowhere in particular. Windows, the panel and the pointer are on one desktop; a window moves between monitors as anywhere. **The panel spans the whole desktop; maximise fills the whole desktop** (gui::desktop, K119). New windows are placed on the desktop by the window manager (`gui::wm`), which is told only the desktop's size (`Report::Reset`).
- **The pointer crossing:** it moves on the desktop; `Layout::at` finds its monitor; the arrow is redrawn at that monitor's scale (`arrow_scale`), and on the GPU the cursor plane gets a new Shape (k229-1). Past the edge of a shorter monitor the desktop still has rows: nothing clamps the pointer to a monitor's height **(guess, from `Layout::desktop` being the tallest)**.
- **Turning monitors on:** QEMU with `-display none` enables only output 0 (entry 408, bug 1). Ctrl+Alt+P, or `Request::Setting { kind: MONITORS }` (display message 23), asks for one or two. The display lays out again and sends the driver a Layout record (`idl/gpu.idl`); the driver rebuilds the resource. A monitor with no size gets 1024x768.
- **Hot-plugging:** `gpu` sees virtio-gpu's configuration interrupt and prints "the display's configuration changed (not acted on yet)" (`user/src/bin/gpu.rs`).
- **EDID:** the `edid` crate reads manufacturer, product, **serial** (number and text), name, **size in cm**, the detailed timings with **mm**, and the preferred mode. `bochs` (edid-1) and `gpu` (edid-2, GET_EDID per enabled scanout) print one line a monitor. **Nothing of it reaches the display**: the monitors' list from the driver to init to the display is rectangles only (`Layout::from_bytes`, 16 bytes each).
- **The test:** `screen64-test`'s two-monitor boot (`kernel/kernel64/scripts/screen-test.sh`): `virtio-gpu-pci,max_outputs=2,xres=2560,yres=1440`, Ctrl+Alt+P, then `2 monitor(s): 2560x1440 at 0 (scale 2), 1024x768 at 2560 (scale 1), one desktop 2304x768`, a click on the second monitor, both outputs' screendumps checked. Its 2560x1600 VGA boot checks every 2x2 square is one colour.

### Settings

- The settings window (`user/src/bin/settings.rs`, K121) has pointer speed, contrast, theme, magnifier, keyboard layout, sound. **No monitors, no scale.**
- The display keeps its own state (zoom, contrast, theme...) in its hold, `display.session` (desktop-19, entry 585). **The monitors' count and layout are not kept**: after a restart of the machine, one monitor again.

### Touch (touch-1, entry 588; touch-2, entry 609; usb-touch-1, entry 641; devices-input-1, entry 628)

- **One frame form:** `abi::display::Touch`, display message 26: up to 10 fingers, each a number and x, y on 0..=0x7FFF.
- **Drivers:** `hid` turns virtio multitouch (protocol B, ABS_MT_SLOT) into frames (`input::touch::Slots`); **only virtio-mmio** devices, so it is tested on AArch64 (`make aarch64-touch-test`, in test64). `usbhid` turns USB HID touchscreens into frames (`hid::report::Frames`, contact counts, hybrid reports; fuzzed). The I2C touchpad is read on the host only (entry 628): it needs an AML interpreter and a GPIO driver first.
- **Gestures** (`gui::gesture`): tap = click, drag, long press = right click, two fingers = vertical wheel. Thresholds in desktop pixels, so the same under the finger at any scale (touch-1's bug 1).
- **Mapping:** `gesture::on_desktop` maps 0..0x7FFF onto **the whole desktop**. With two monitors a touchscreen covers both, stretched. No horizontal scroll, no pinch, no edge swipes.

### Facts this note found in the code

- **`gui::protocol::SIZE_MAX` is 2048** (a window's width or height). A maximised window drawn at 2x on a 2560x1440 monitor is 2560 wide; on 4K, 3840. Per-window scale needs a bigger limit, and windows of up to 33 MB.
- **`Event::Opened` decodes only at exactly 10 bytes** (`gui/src/protocol.rs`). A scale cannot be appended to it without old programs refusing it: it needs a new event.
- **`SCREENS_PAGES_MAX` (32 MiB) fits one 3840x2160 screen (31.6 MiB) and no second monitor beside it.** Two 4K monitors need 64 MiB, a kernel constant (TheKernel, `devices`).
- **The terminal computes its own desktop size** from INFO's framebuffer (`term.rs`: `gui::screen::desktop(fb.width, fb.height)`). With two GPU outputs that framebuffer is the side-by-side resource, so a terminal started after Ctrl+Alt+P would size itself for the wrong desktop **(guess: not seen in a boot; harmless while it fits)**. The display should be the one place that knows the scale.
- **QEMU 10.2.1** has `virtio-multitouch-pci` and `-device` (virtio-mmio), `virtio-tablet-*`, `usb-tablet`; `virtio-gpu-pci` has `max_outputs`, `xres`/`yres` (output 0 only), `edid`, and `outputs=[{"name":...}]` (each output's monitor name in its EDID **(guess: the name only, no serial or size)**).

## 2. The goal, and "done when"

**Goal:** each monitor has its own scale, chosen well and changeable; programs that can draw at that scale do, so text is sharp; the desktop spans monitors placed as they stand on the desk, each with its own maximise and the panel where the user wants it; touchscreens drive their own monitor with the usual gestures.

**K232 is done when** (proposed, for the user):
1. A scale per monitor: chosen from the EDID's size (pixels per inch) where known, else from pixels as today; changed by the user in settings; kept per monitor (by its EDID identity) across restarts.
2. Sharp text at scale 2 in the toolkit's programs, the terminal, the editor and the browser: they draw at the monitor's pixels. A program that does not know about scales still works, enlarged as today.
3. Two or more monitors placed left, right, above or below; maximise and snap fill one monitor; new windows open on the monitor with the pointer; the magnifier works on every monitor; a monitor connected or removed while running is taken (virtio-gpu's configuration interrupt).
4. A touchscreen maps to one monitor (the user's choice, kept); horizontal scrolling and pinch reach programs.
5. Measured: a whole frame, a drag, key to screen and a printed line at 2560x1440 and 3840x2160, before and after each step (`composebench64-test`, `deskbench64-test`), on KVM and TCG.
6. Tested in QEMU every night: two virtio-gpu outputs at two scales, a 4K EDID, a multitouch device on the PC and on AArch64.

**What M8 needs of it:** item 3's two monitors (the user's manual test), and item 2 for the browser's pages to be readable on a 4K panel. **What K229 needs:** the window's scale and buffer size in physical pixels (item 2), before its step 6 (a window as a GPU buffer).

## 3. The options

### (a) The scaling model

**Where the scaling happens:**

| | (a1) The display scales everything (today) | (a2) Programs draw at their monitor's scale | (a3) Programs draw at the highest scale; the display scales down |
|---|---|---|---|
| Text on a 2x screen | enlarged pixels, blocky | sharp | sharp on the 2x monitor, filtered on the 1x |
| Programs' work | none | redraw at a new size when the scale changes | none after the first |
| Window memory at 2x | 1x | 4x | 4x everywhere, also on a 1x monitor |
| The display's composition | desktop pixels, then the doubled present (0.9 ms at 2560x1440) | the monitor's pixels: **(guess)** 1.5-2x today's whole frame at 2560x1440, ~8.9 ms at 4K on the host model | the monitor's pixels, plus a downscale per window on 1x monitors |
| Old programs | as now | enlarged by the display, as now | enlarged by the display |
| Who does it | Linux X11 with integer scaling, Windows' "bitmap stretching" | Wayland (`wl_surface.set_buffer_scale`), Windows per-monitor-aware v2, macOS | macOS for its "looks like" modes |

**Recommended: (a2), with (a1) kept for every program that does not ask.** A program says it can draw at any scale; until it does, the display enlarges it exactly as today. So every program keeps working, and the toolkit, the terminal, the editor and later NetSurf are moved over one at a time.

**Integer or fractional:**
- **Integer (1, 2, 3) first.** Every pixel stays square; the bitmap 5x8 font stays sharp; the display's enlargement of old programs is exact.
- **Half steps (1.5, 2.5) later, if the user wants them.** The toolkit draws its text at `TEXT_SCALE` = 2 (`gui/src/toolkit.rs`), so at 1.5 its font pixel is 3 screen pixels: still sharp **(guess: not tried; the terminal's 5x8 ASCII at its own size would not be)**. Old programs on a 1.5 monitor would need a non-integer enlargement, blurry. Wayland does fractional scales with a separate protocol (`wp_fractional_scale_v1` plus viewports) for the same reason.
- **Any fraction (1.25)** only with every program drawing at that scale. Not proposed.

**A window across two monitors of different scales:**
- **The window's scale is that of the monitor holding most of it**, changed only when another monitor holds clearly more (**(guess)** 60 %, so a window dragged across does not redraw on every pixel). The program is told; it redraws once.
- **Its part on the other monitor is resampled by the display**: up by an integer (squares, as today) or down by an integer (a 2x2 or 3x3 box average: a new `gfx` operation, host-tested). Windows and macOS do the same.
- **While a window is dragged**, it is not told until the drag ends **(guess: Windows does this; it avoids a redraw per frame)**.

### (b) The protocol (`idl/window.idl`, TheJat-WSL's to agree)

- **What it must carry:** the scale a window should draw at; a change of it; and the window's size in the program's pixels. Today every number in the protocol is the window's own pixels (Damage, Pointer, Caret, Resized), and that can stay: **the program always works in its buffer's pixels**. The display keeps each window's place and size on the desktop in desktop pixels and converts. Wayland chose logical units for input instead; for TheTaaJ, one unit for the program is simpler, and the program is told its scale to size its text.
- **Proposed (numbers checked against every branch of both machines today; to be checked again and announced before use, entry 408's bug 5):**
  - request **`Scales` 18** (program to server, nothing after it): "I draw at any scale you give." Old programs never send it and stay at scale 1, enlarged.
  - event **`Scale` 22** (server to program): `scale: u8` (1 to 3; later `u8` in halves if half steps come). Sent after `Scales` and whenever the window's monitor changes scale; it is followed by a **`Resize`** to the new buffer size, answered by `Resized` as today. So a program that handles Resize already does the right thing for the size, and only has to draw its text and lines bigger.
  - **`SIZE_MAX` 2048 to 8192**, for a window maximised on a 4K or 5K monitor at 2x. Programs that check it themselves are unaffected (they only get bigger Resizes after `Scales`).
  - **Wallpaper** (request 13) is "stretched to cover the desk": unchanged.
- **Compatibility:** `Opened` is unchanged (it decodes only at 10 bytes). A program that never sends `Scales` sees nothing new. The C binding (`libc`'s window part, c-window-1, entry 963) and `taaj::app` get the new request and event; `taaj::app` handles them for every toolkit program.
- **The window manager's protocol** (`gui::wm`, MaK-WSL's, not in `idl/`): `Report::Reset` grows the monitors' rectangles on the desktop, so maximise, snap and placement can use them.

### (c) Monitors

- **Layout model:** each monitor a rectangle on the desktop in desktop pixels, anywhere (left, right, above, below), not overlapping, touching at an edge; one is the **primary** (the panel's, new windows' first choice). The desktop is their union; the pointer is clamped to it (no rows below a shorter monitor). Mirroring (two outputs showing one rectangle) is a later option; virtio-gpu can do it by giving two scanouts the same rectangle.
- **The driver's side:** today one resource with the outputs side by side. That can stay: the desktop layout is the display's, and the driver's resource layout only says where each output's pixels are. A monitor placed above another on the desktop still sits beside it in the resource.
- **Identity and hot-plug:** the `gpu` driver tells the display each output's EDID identity (manufacturer, product, serial or serial text, name), its size in mm and its preferred mode, on the answer channel `Hello` already gives it (k229-1). On the configuration interrupt it asks GET_DISPLAY_INFO and GET_EDID again and says what changed; the display lays out again (`set_monitors` already does the rest: the resource rebuilt, windows outside brought back). `bochs` and the firmware's screen stay one monitor.
- **Settings kept per monitor** by identity: its scale, its place, primary or not, on or off. Where kept: the settings service, keys such as `display.monitor.<vendor>-<product>-<serial>.scale` **(the key form is TheJat-WSL's to agree)**. A monitor with no serial (QEMU's give none **(guess)**) is known by its name and output number.
- **Workspaces, maximise, panel:** maximise and snap fill the monitor holding the window's middle. **One panel, on the primary** first (simplest, and what M8's test needs); a panel per monitor (each with its own windows' tasks) is an option to ask the user. Workspaces are K233's (windows), not this item's.
- **Focus across monitors:** keyboard focus stays the focused window's, whatever monitor; new windows open on the monitor with the pointer; Alt+Tab covers every monitor. No per-monitor focus.
- **Default scale from the size:** pixels per inch from EDID's mm; scale 2 at **(guess)** 180 dpi and up, 3 at 270 and up, the size rule when there are no mm. **(Decided 2026-12-25, built in desktop-k232-2: 2 from 170 dpi, 3 from 300; 1 when the EDID gives no size.)** A 27-inch 2560x1440 monitor (109 dpi) becomes 1, as entry 227 wished; a 13-inch 2560x1600 laptop (232 dpi) stays 2.

### (d) Touch

- **Input paths:** virtio multitouch (protocol B) and USB HID touchscreens already make `Touch` frames. Missing: `hid` drives only virtio-mmio, so **the PC has no virtio touch path** (`virtio-multitouch-pci`); the I2C touchscreen of real laptops waits for K220's AML and GPIO work. Recommended: `hid` takes virtio-input over PCI (the `virtio` crate's modern transport is already used by `gpu`), so the PC's boots test touch too.
- **Mapping a touchscreen to its monitor:** `on_desktop` maps to the whole desktop today. Proposed: to one monitor's rectangle, the primary by default, the user's choice kept by the touch device's identity (USB vendor:product, or virtio's name) and the monitor's. Linux does the same with `xinput map-to-output`. A laptop's built-in panel (eDP) and built-in touchscreen belong together; on real cards the connector type says which is built in.
- **Gestures:** horizontal two-finger scroll needs a horizontal wheel in the pointer report and in `window.idl`'s Wheel (a new axis field, or a new event; TheJat-WSL's). Pinch to zoom: a `Zoom` event to the window (the terminal and the browser use it; others ignore it). Edge swipes: the panel's menu from the left, the task list from the right **(proposed; the user's choice)**. Touchpads (K220) feed the same `gui::gesture`, with three-finger gestures later.
- **Thresholds in millimetres**, once the monitor's mm are known: today they are desktop pixels, the same on a 13-inch and a 24-inch full-HD screen (touch-1's limits).

### (e) Performance

- **Today's numbers to beat** (KVM, MaK-WSL, medians): 2560x1440 at scale 2: whole solid frame 1.8 ms (VGA) / 2.5 ms (virtio GPU), doubled present 0.9 ms, translucent frame 2.0 ms (k229-2). 1920x1080: solid 1.57 ms, translucent 2.1 ms. A two-monitor desktop of 2304x768 composed in 10.1 ms before display-present-1 and k229-2 (entry 408; not measured since).
- **What (a2) costs:** a window drawn at 2x is composed at the monitor's pixels, four times the pixels of its desktop area, but the present becomes a plain row copy. **(guess)** A whole solid 2560x1440 frame at physical size is close to a 1920x1080 frame times 1.8, ~2.8 ms, against 1.8 ms today; at 3840x2160 ~6-9 ms (the host model's 8.9 ms). So **sharp text costs CPU on big screens**, and that is K229's case for the GPU and k229-2's for bands on several CPUs. Only the damaged parts are composed, so typing and scrolling cost less than whole frames.
- **Window memory:** a 2x window is four times bigger; a maximised 4K window 33 MB. The program's own memory, counted against it as today.
- **Every step measured** with `composebench64-test` (whole frames at three sizes, a line, a drag) and `deskbench64-test` (a drag, key to screen, the pointer), before and after, KVM and TCG.

## 4. The recommended plan

**In short:** first the scale by hand and a measurement of composing at the monitor's own pixels (small, no protocol change); then monitors known by their EDID and kept; then the layout and maximise per monitor; then, with TheJat-WSL's agreement, the window protocol for sharp programs; touch alongside.

| Step | Branch | What | Test, and the number it must show | Who |
|---|---|---|---|---|
| 1 | `k232-scale-1` | **The scale by hand, per monitor, and its cost measured.** `display scale N [MONITOR]` and a `SCALE` display message (monitor, scale 1-3; 0 = the automatic one); `gui::screen::Layout` takes an override; the desktop laid out again through `set_monitors`' path. `composebench64-test` gets boots at 2560x1440 scale 1 and 3840x2160 scale 1 and 2 (virtio GPU, `xres=3840,yres=2160`: fits the 32 MiB), which measure composing at the monitor's pixels: the cost of step 4's sharp windows before writing them. | Host tests of the override; `screen64-test`-like boot: `display scale 1` on the 2560x1440 monitor gives `2560x1440 at 0 (scale 1)` and a 2560x1440 desktop; whole-frame ms at 2560x1440 scale 1 vs 2, 3840x2160 at 1 vs 2 | MaK-WSL; the message number announced |
| 2 | `k232-monitors-1` | **Monitors known.** `gpu` sends each output's identity, mm and preferred mode on Hello's answer channel (`idl/gpu.idl`: a new reply `Monitor`); the display chooses the default scale by dpi; the scale and on/off kept per monitor in the settings service; the configuration interrupt acted on (GET_DISPLAY_INFO and GET_EDID again, the display told). The terminal told its desktop by the display, not computing it. | Host tests (dpi rule, identity, the kept keys); boot: `virtio-gpu-pci,max_outputs=2,outputs=[{"name":"A"},{"name":"B"}]`, the display's line names both monitors; `display scale 1` survives a restart of the display and of the machine (two boots on one disk) | MaK-WSL; keys and `gpu.idl` agreed |
| 3 | `k232-layout-1` | **Monitors placed, each its own.** Monitors anywhere on the desktop (above, below), a primary; the pointer clamped to them; maximise and snap per monitor; new windows on the pointer's monitor; the panel on the primary; the magnifier on the pointer's monitor; `gui::wm`'s Reset with the monitors; a Screens page in the settings window. | Host tests (layout, clamping, maximise per monitor); the two-monitor boot: Alt+F10 on the second monitor fills 1024x768, not 2304x768; the second placed below: a click below the first lands on it | MaK-WSL; the settings keys agreed |
| 4 | `k232-touch-1` | **Touch on the PC, and to its monitor.** `hid` drives virtio-input over PCI; `gesture::on_desktop` maps to one monitor's rectangle (the primary, or the kept choice). | `touch-test.sh` on the PC with `virtio-multitouch-pci` and two monitors: a tap at the second monitor's middle clicks there only when mapped to it | MaK-WSL (`devices` for `hid`) |
| 5 | `k232-window-scale-1` | **Sharp programs.** `window.idl`: request `Scales`, event `Scale`, `SIZE_MAX` 8192. The display composes into a back buffer at each monitor's pixels; windows that sent `Scales` are copied as they are, the rest enlarged (today's `copy_scaled_at`, now per window); its own frames, panel and menus drawn at the monitor's scale. `taaj::app` and the toolkit draw at the scale (`Glyphs` at `TEXT_SCALE * scale`); the terminal and `edit` first. | Screendump: a toolkit window's text on the 2560x1440 monitor has pixels that are not 2x2 squares (sharp), an old program's still are; `composebench` against step 1's scale-1 numbers; `cat v300` and key to screen against today | MaK-WSL builds; `window.idl` agreed with TheJat-WSL first; the C binding (libc) TheJat-WSL's |
| 6 | `k232-straddle-1` | **A window across two scales:** the majority rule with its margin; the other part resampled (`gfx` box-filter downscale, host-tested); no rescale during a drag. | Host tests of the downscale and of the rule; boot: a window dragged from the 2x to the 1x monitor gets one `Scale 1` and one Resize | MaK-WSL |
| 7 | `k232-gestures-1` | Horizontal scroll and pinch to the window (`window.idl`: Wheel's axis, a `Zoom` event); thresholds in mm; edge swipes if the user wants them. | `touch-test.sh` recordings; the terminal zooms on a pinch | MaK-WSL; `window.idl` agreed |
| 8 | later | Half steps (1.5), if the user asks; NetSurf at 2x (K235, `libnsfb`'s surface told its scale); the GPU doing the scaling (K229 step 5); 64 MiB of screens for two 4K monitors (`SCREENS_PAGES_MAX`, TheKernel); real cards' connectors and hot-plug (K217) | - | to decide |

### ABI and IDL changes, every one

- **`abi::display` / `idl/display.idl`** (display messages): `SCALE` (step 1; 28 is the next free on every branch today). Announced before use.
- **`idl/gpu.idl`** (MaK-WSL's two programs, TheJat-WSL reviews as in mail 321): a `Monitor` reply on Hello's answer channel, driver to display (step 2): output, identity, mm, preferred mode, connected or not; sent at start and on each change.
- **init's INFO to the display and the terminal** (TheJat-WSL's file): unchanged if the monitors' identities go on `gpu.idl`'s channel. The terminal's own desktop computation is replaced by asking the display (step 2) **(to agree: or init passes the layout to the terminal too)**.
- **`idl/window.idl`** (TheJat-WSL's to agree): request `Scales` (18), event `Scale` (22), `SIZE_MAX` 2048 to 8192 (step 5); Wheel's horizontal axis and a `Zoom` event (step 7). Numbers checked against every branch today; to be checked again.
- **`gui::wm`'s protocol** (not in `idl/`, MaK-WSL's): Reset with the monitors (step 3).
- **The settings service's keys** (TheJat-WSL's to agree): per monitor (scale, place, primary, on) and per touchscreen (its monitor).
- **Kernel ABI:** none for steps 1-7. Two 4K monitors later need `SCREENS_PAGES_MAX` at 64 MiB.

### What stays true at every step

- A program that knows nothing of scales works exactly as today.
- The display is the one place that decides scales and layout; programs are told, never compute them.
- A window's buffer is written only by its owner; the display reads it (K229's rule).
- Drivers in user space; init restarts the display or `gpu` and the monitors come back as kept.
- Every step measured against the one before it, on KVM and TCG.

## 5. Open questions

**For TheJat-WSL:**
1. `window.idl`: is the shape above right - the program always in its buffer's pixels, an opt-in `Scales` request, a `Scale` event before a `Resize`? Or logical units for input, as Wayland?
2. `SIZE_MAX` to 8192: does anything of yours (the C binding, `browse`, the chooser) size buffers from it?
3. The settings keys per monitor: the key form, and whether settingsd should validate them.
4. `screen-test.sh`: may step 1 add a `display scale 1` check to the two-monitor boot, and step 2 a second boot on the same disk (the kept scale)? Or a new script of MaK-WSL's?
5. The terminal's desktop size: from the display (a new display message), or from init's INFO with the layout?
6. Can TheJat-WSL's or TheJat-VM's QEMU show two outputs in a window (`-display gtk` or `sdl`), so a real hot-plug (resizing or closing the window) can be tried by hand?

**For the user:**
1. Integer scales first, half steps (1.5) only if asked: right?
2. The default scale from the monitor's inches (a 27-inch 2560x1440 at 1, a 13-inch laptop at 2) rather than from pixels alone: right? **Answered (the user, 2026-12-25): yes - the EDID's physical size; about 2x above ~170 dpi, 1x below; 1x when the EDID gives no size; `display scale` by hand still overrides it, per monitor. Built in desktop-k232-2 (journal `1395-desktop-k232-2.md`): 2 from 170 dpi, 3 from 300, a monitor's part of the desktop never under 1024x600 by it; screens nothing tells the size of keep the size rule.**
3. One panel on the primary monitor, or a panel on each?
4. Edge swipes on touchscreens: wanted, and which?
5. Sharp text costs the CPU on big screens (**(guess)** ~1.5x a whole frame at 2560x1440): build step 5 before K229's GPU composition, or after it?
6. "Done when" above: is it the right list for K232, and is item 3's hot-plug needed for M8, or only two monitors turned on by hand?
