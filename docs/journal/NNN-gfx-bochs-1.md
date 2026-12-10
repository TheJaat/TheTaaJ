# The screen's mode changed: QEMU's standard VGA (gfx-bochs-1: K217's first modesetting driver)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09 (night). Wave 3 of the user's day of development. From `main`; stands alone (gfx-intel-1's design note chose this device first).*

## Why

TheTaaJ has always drawn on the framebuffer the firmware set up, in the firmware's mode, until it is switched off. K217 is real display drivers, and gfx-intel-1's design note put **QEMU's own displays first, as the model**: every driver has the same parts - the modes it offers, setting one, the framebuffer it gives - and only QEMU's can be tested in every boot. The standard VGA (`-vga std`, PCI 1234:1111, also `-device bochs-display`) is the simplest: its mode is a handful of 16-bit registers (Bochs' "DISPI" interface) in BAR 2, and its framebuffer is BAR 0. It is also the screen every x86 boot test already has.

## What changed

- **`bochs/`** (new crate, `no_std`, no `unsafe`, host-tested): the DISPI registers by index, behind a `Registers` trait. `Dispi::new` checks the ID (0xB0C0-0xB0C5) and reads the video memory's size (register 10, in 64 KiB units; BAR 0's size if 0); `current()` reads the firmware's mode; `check(w, h)` refuses a size of 0, over the interface's 16000x12000, a width not a multiple of 8, or more than the memory; `set(w, h)` writes the mode as Linux's `bochs` driver does - ENABLE 0, BPP 32, XRES, YRES, BANK 0, VIRT_WIDTH, VIRT_HEIGHT, the offsets 0, ENABLE with the linear framebuffer - and reads it back (`NotTaken` if the device did not take it); `modes()` the common ones that fit.
- **`user/src/bin/bochs.rs`** (new driver program, in the kernel's programs on both CPUs): maps BAR 2, keeps the firmware's mode until asked, and serves **`screen.mode`**: `""` lists the modes (the current first), `"WxH"` sets one. On a new mode it sends init `"framebuffer"`, the description (pitch `w * 4`, xRGB) and a copy of **BAR 0's handle - the whole video memory**, so a mode bigger than the firmware's (whose handle covers only its own screen) is drawn on in full.
- **`user/src/bin/mode.rs`** (new, on the disk, `user/manifests/mode.manifest`: `uses screen.mode`): `mode` lists, `mode 800x600` sets; the driver's refusals are printed (`mode: 801x600: not a size it takes...`).
- **`devices`**: a row for 1234:1111 (`bochs`, `Kind::Gpu`); `Kind::Gpu`'s most is now 2 - a virtio GPU and a standard VGA side by side must both be driven, each has its own driver and init keeps them apart. The tests say so (the VGA was "no driver" before).
- **`servicefile`**: the fact `bochs` - QEMU's standard VGA is there **and** is the screen the firmware set up. **`user/services/bochs.service`**: `when bochs`; its device, its requests, a channel to init; `serves screen.mode`. `init.conf` starts it after the terminal. The shell's namespace gains `screen.mode` (and `EXPECT_NAMES` with it).
- **`init`**: keeps the VGA's device apart from a virtio GPU's; makes the driver's two channels; watches the one its new screens come on (`WATCHED_OWN` 4 → 5). The screen is now a `Cell` (`screen_now`, `fb_memory_now`): on a new screen it is replaced, and the **display and the terminal are stopped and started again on it** - the normal restart path, where `launch` sends each its INFO with the current screen (the display reads its screen only at start). Their windows survive it (the hold, K146). Such an end is marked `renewing` and **not counted** against the service's restarts: trying three modes in 30 s must not make init give up on the display.

### Why init restarts the display rather than the display changing its screen

The display (`display.rs`, the desktop lane's) reads the screen once, at start. Teaching it to take a new size while running - re-laying out the desktop, the windows, the cursor, the scaling for screens of many pixels (K124) - is a change to the desktop lane's biggest file. Restarting it on the new screen costs a blink and needs nothing of it: everything it does at start (the scale, the layout, the windows taken back from its hold) is already right for any size. The desktop lane can later take a new screen live (a `SCREEN` message on `display.rx`, the same description and memory) and init would send that instead of stopping it - told in the mailbox.

## How I checked it

- Host tests: `bochs` (3: the firmware's mode read and another set, off first and on last; sizes refused with nothing written; a device that is not DISPI, an old one that does not say its memory, one that ignores the writes; `parse_size`); `devices` (5, the VGA and bochs-display now driven, two GPUs taken); `servicefile` (11).
- `cargo check --release` of `init`, `bochs`, `mode` for x86-64 and AArch64: clean.
- Boot: `make mode64-test` (new; KVM, under the test lock), run four times to find bugs 3-5 below. On the last run every log check passed:
  - `[bochs] QEMU's VGA, 16 MiB: the firmware's 1024x768 kept until another is asked`;
  - the modes listed, the current first: `1024x768 640x480 800x600 1280x720 1280x800 1280x1024 1600x900 1920x1080 2560x1440`;
  - `[bochs] the screen is now 800x600`, init's line, `[init] display stopped for the new screen - starting it again`, `[display] painted the 800x600 screen`;
  - the same for 1280x800, larger than the firmware's screen;
  - `801x600: refused`;
  - the shell answering after it all.
  The saved screens are 800x600 and 1280x800, with 85 colours each. That run then failed only at the screens' check (bug 5). The fixed check passes on that run's two pictures. A fifth run, with the see: texts made exact and the check fixed, passed: `mode: 1024x768 at boot, then 800x600, then 1280x800; 801x600 refused` and `mode64-test passed`. Then `make boot64-test screen64-test` passed, with the driver now started on every standard-VGA boot.

## Bugs

1. **Found reading init before writing the service:** `Kind::Gpu` was driven once a machine (`most` 1), so on a PC with the standard VGA *and* a virtio GPU the one found first took the only place and the other had no driver - with the VGA's driver new, it would have been the virtio GPU that went undriven, a regression for `-device virtio-gpu` machines that keep QEMU's default VGA. Now 2; proof: `the_first_of_a_kind_is_driven_and_inputs_up_to_four` takes two and refuses a third.
2. **Found the same way:** stopping the display for a new screen goes through init's restart path, which counts ends - three mode changes in 30 s would have been "display ended 3 times in 30 s - giving up on it", a black screen. Now marked `renewing` and not counted (above).

3. **`mode 800x600` listed the modes instead (boot, first run).** `taaj::arguments()` is what follows the program's name, and `mode.rs` took the second. Proof: the log showed `[bochs] asked for the modes` four times and no change. Fixed: the first.
4. **The display faulted at every start on the 1280x800 screen (boot, second run).** 800x600 worked. At 1280x800, `[process] page fault ... user write at 0x...300000: page not present`, five times, then `display ended 5 times in 30 s - giving up on it`. The cause: a service's grants are looked up once, when init makes it, so the display's `fb.memory` stayed the firmware's handle, which covers 1024x768x4 = 3 MiB. 800x600 fits in that; 1280x800 (4 MiB) does not. Fixed: on a new screen, init replaces the old handle in every service's grants. Proof: the third run painted 1280x800 with no fault.
5. **The test was wrong twice (third and fourth runs).** Its `see:` waits named words, not the exact text qemu-boot looks for, so each step waited its ten seconds and the screens were saved before they were painted; and It wanted more than one colour in the top 16 rows; at 1280x800 the desktop's bar is one colour there. Both pictures have 85 colours. The check now asks for more than 8 colours over the whole screen.

## What is still missing

- A **new screen taken live** by the display (above; the desktop lane's).
- **EDID**: the modes offered are a fixed list that fits the memory, not the monitor's. QEMU's VGA has an EDID blob in BAR 2 at 0 (`edid=on`); reading it is the next step and the same code real cards need (over I2C/DDC there).
- **Vertical blank and flips**: DISPI has a virtual height and Y offset - double buffering by panning, the model for page flips on real hardware.
- A setting to keep the chosen mode across boots (`settings`, K150).
- **virtio-gpu** modes (`GET_DISPLAY_INFO`, a new scanout size) through the same `screen.mode` - the second model driver.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- Host tests: `bochs` (3: the firmware's mode read and another set, off first and on last; sizes refused with nothing written; a device that is not DISPI, an old one that does not say its memory, one that ignores the writes; `parse_size`); `devices` (5, the VGA and bochs-display now driven, two GPUs taken); `servicefile` (11).
- `cargo check --release` of `init`, `bochs`, `mode` for x86-64 and AArch64: clean.
- Boot: `make mode64-test` (new; KVM, under the test lock), run four times to find bugs 3-5 below. On the last run every log check passed:
  - `[bochs] QEMU's VGA, 16 MiB: the firmware's 1024x768 kept until another is asked`;
  - the modes listed, the current first: `1024x768 640x480 800x600 1280x720 1280x800 1280x1024 1600x900 1920x1080 2560x1440`;
  - `[bochs] the screen is now 800x600`, init's line, `[init] display stopped for the new screen - starting it again`, `[display] painted the 800x600 screen`;
  - the same for 1280x800, larger than the firmware's screen;
  - `801x600: refused`;
  - the shell answering after it all.
  The saved screens are 800x600 and 1280x800, with 85 colours each. That run then failed only at the screens' check (bug 5). The fixed check passes on that run's two pictures. A fifth run, with the see: texts made exact and the check fixed, passed: `mode: 1024x768 at boot, then 800x600, then 1280x800; 801x600 refused` and `mode64-test passed`. Then `make boot64-test screen64-test` passed, with the driver now started on every standard-VGA boot.
