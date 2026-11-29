# A faster pointer, and the screen at its own size

*Journal entry #NNN · a step, MaK-WSL/desktop's group A of 2026-11-29: K46's last part (pointer acceleration), K124 (a screen of many pixels scaled) and K39 (the screen's own size), written on MaK-WSL. The day's list is grouped by the files it changes (input and screen, text, the desktop's shell, the toolkit and applications, virtio-gpu), a branch and an entry for each group.*

## Why

A mouse moved as many pixels as it counted: crossing a 1920-pixel screen took a long sweep. And the loader asked the BIOS for 1024x768 whatever the screen was, so a 1920x1080 panel showed TheTaaJ blurred by its own scaler; a 2560x1600 laptop, at its own size, would show TheTaaJ's 8-pixel font far too small to read.

## How it works

- **Acceleration** (`input::pointer::Acceleration`): the X Window System's old rule, report by report - a move of up to 4 counts is taken as it is, what is past 4 is multiplied (levels 0 to 3: 1, 1.5, 2, 3 times), in the direction moved. A mouse reports 100 to 200 times a second, so the counts in one report are its speed. The fraction of a pixel left by the division is kept for the next move. It depends on the reports alone, not on time: the same moves give the same pointer under any load. A tablet says where it is and is never accelerated.
- **`display accel LEVEL`** (`abi::display::ACCEL`, through the terminal's link as the other display commands): level 1 at start.
- **The screen's own size** (K39, TheBootloader): the BIOS loader asks for the screen's EDID (VBE function 4F15h) and reads its native size from the first detailed timing; if the BIOS has a 32-bit mode of exactly that size it takes it, and says "the screen's own", else 1024x768 as before. The UEFI loader reads the EDID protocols and changes the GOP mode to that size when the firmware chose another (OVMF already chooses it; a PC's firmware may not).
- **A screen of many pixels** (K124, `gui::screen`): the screen's size is all there is to go by, so 2560x1440 and more is scaled twice (a 2560x1600 laptop, 4K and 5K monitors), three times 1920x1080 and more (8K) three times. The display lays the desktop out at the screen's size divided by the scale - the windows, the band, the pointer's position, all in those pixels - and copies what it composed to the screen with each pixel a square (`gfx::Surface::copy_scaled`); the arrow is drawn as big (`gfx::Pointer::scaled`). The terminal places its window on the same desktop. A whole number keeps every pixel sharp; programs know nothing of it.

## Bugs

**1. Two AArch64 tests failed to build: my edit, not a bug.** `aarch64-gui-test` and `aarch64-edit-test` were run after the PC's pointer tests, in one go in the background, while I went on to K124; they built `display` half-edited (`missing field scale in initializer of Screen`). Run again with the finished code, they passed. The rule I keep since: no source edit while a test builds from the tree.

**2. Every PC test's screen became 1280x800.** With the loader taking the screen's own size, `screen64-test` saw its clicks at (640, 400) and on, not (512, 384): QEMU's standard screen says, in its EDID, that it is 1280x800 (the size OVMF had always chosen from it - why UEFI boots were 1280x800 and BIOS boots 1024x768). The loader did what it should; every test's windows and clicks are worked out for 1024x768. So `qemu-boot.sh` gives a BIOS boot a screen that says 1024x768 (`-vga std -global VGA.xres=1024 -global VGA.yres=768`): the loader still makes its choice from the EDID on every boot, and the tests' screen is as before. Two ways that did not work, on the way: the screen added as a device of its own (`-vga none -device VGA,...,addr=02.0`) - QEMU's default network card already holds slot 2 then; and the `-global` options without `-vga std` - QEMU's BIOS then gave the loader no mode it took, and the boot had no framebuffer (`framebuffer: none`), reproduced three times; with `-vga std` named, the same options give 1024x768. Why, I did not find. A UEFI boot (`-bios`) and a test that brings its own screen (`-vga`) are left alone. `make run64` (BIOS) now shows 1280x800, as `make run64-uefi` always did.

**3. A test of mine that did not build, added while the full test ran.** The coverage floor of `gfx` is 100%, and `copy_scaled`'s early return for a rectangle off its source had no test: I added one to the tree while `make test64` was building, as it would only add coverage. It read `pixels` while the surface still borrowed it - it did not compile, and failed `coverage` and `kernel64-test`, the two parts that build `gfx`'s tests. Fixed (the check after the surface's last use), and the lesson of bug 1 again: no source edit during a test, not even a test.

## How I checked it

- **Host**: `input` (a slow move as it is, level 0 never, a fast one further in its direction, the fractions kept, the integer square root); `gfx` (a scaled copy, cut at the edge; a scaled arrow, and what it covered put back); `gui` (which screens are scaled, and to what).
- **The tests that click to the pixel after a mouse's moves** (`screen64-test`, `gui64-test`, `edit64-test`, `usb64-test`, `aarch64-screen-test`) type `display accel 0` first; all passed. `screen64-test` then sets level 2 and moves 20 counts: 4 + 16 x 2 = 36 pixels, the click at (819, 527), on both machines.
- **`screen64-test`'s second boot**: a screen whose EDID says 2560x1600 (`-device VGA,edid=on,xres=2560,yres=1600`): the loader takes that mode, the desktop is 1280x800, the terminal where a 1280x800 screen puts it, a click 100 right and 50 down from the middle at (740, 450), and every 2x2 square of the screen's picture one colour. By hand also 1920x1080 (taken as it is, not scaled), and UEFI with a 1920x1080 EDID (OVMF chose it itself).
- `make test64`: passed but four parts: `coverage` and `kernel64-test` (bug 3), and two flakes - `aarch64-make-test` (the kernel's fscheck under the run's load, the third time today: now K?-fscheck-under-load) and `log64-test` (the shell got `ls /var/log/crasshes`, a key repeated: K?-repeat-under-load). `make test64-again`: all four passed.

## What is still missing

- **The scale by hand**: it is chosen from the screen's size; a 2560x1440 monitor on a desk may want 1. The screen's inches are in its EDID, not yet read.
- **Fractional scales** (1.5): not done - a font pixel cannot be 1.5 pixels and stay sharp; that needs the scalable fonts of K117.
- **Programs drawing at the screen's own pixels** (sharper text at scale 2): they draw at the desktop's, and are enlarged.

## Testing note

```
make screen64-test
```

| Look for | You should see |
|---|---|
| `build/screen64.log` | `[display] pointer acceleration 2`, then the last click `left button at (819, 527)` |
| `build/screen64.log.big` | `framebuffer    2560x1600`, `[display] a screen of many pixels: the desktop is 1280x800, each of its pixels 2x2` |

By hand: `make run64`, then `display accel 3` and move the mouse fast; `display accel 0` for one pixel a count. A big screen: `make run64 RUN_SCREEN=2560x1600` (new: QEMU's screen says it is that size) - everything twice as big, and sharp; `RUN_SCREEN=1920x1080` is taken as it is.

Automated: `make screen64-test`, `make test64`
