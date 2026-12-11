# touch-2: hid sends a virtio touchscreen's fingers to the display, and the touchscreen boot test (K232)

Branch `touch-2`, MaK-WSL/devices (Track E), 2026-12-10, in TheTaaJ and TheKernel. It is stacked on Track F's `touch-1`: merge `touch-1` first.

## Why

`touch-1` (Track F) gave the display one frame form for a touchscreen's fingers (`abi::display::Touch`, message 26), `input::touch::Slots` to make those frames from Linux's multitouch protocol B, and the gestures (`gui::gesture`). No driver sent the frames yet. Track F proposed the change to this lane's files as a patch (`hid.rs`, `virtio/src/lib.rs`). This branch reviews it, applies it with one change, and adds the boot test their journal asks for.

Searched first (`git log --all`, every branch): there was no other multitouch work.

## What

- **virtio's `kind()`:** a device that reports ABS_MT_SLOT, ABS_MT_POSITION_X and ABS_MT_POSITION_Y is a `Touchscreen`. This is checked before the tablet, because a touchscreen may report ABS_X and ABS_Y too, for old readers.
  - **The change from Track F's patch:** ABS_MT_SLOT is required. `Slots` reads protocol B. A protocol-A device reports every finger's position with no slot, which would make one finger jumping between places. Such a device stays the tablet its ABS_X and ABS_Y make it, or is nothing this system uses. The coordinator agreed.
- **hid, as Track F wrote it:**
  - a touchscreen gets a `Slots` with its own MT axes' ranges;
  - each frame it makes goes to the display;
  - it sends no pointer reports of its own: the display's gestures make those.
- **`qmp-type.py`:** new tokens for fingers.
  - `@touch,SLOT,ID,X,Y`, `@move,...` and `@lift,SLOT,ID`, with several fingers joined by `/` into one frame;
  - `@wait,MS`.
  - Each token is one QMP `input-send-event` of `mtt` events, which QEMU ends with one SYN_REPORT.
  - Pixels are turned into 0..32767 as `@at` does. QEMU 10.2's schema, read from `query-qmp-schema`, wants a type, slot, tracking id, axis and value in every `mtt` event.
- **`touch-test.sh` and `make aarch64-touch-test`** (in TheKernel and the Makefile, part of test64): AArch64 with ramfb, a virtio keyboard and `virtio-multitouch-device`. It has no tablet and no mouse, so every pointer report comes from the fingers.
  1. A tap on counter's +1: `[display] left button at (265, 247)`, `[counter] clicks: 1`.
  2. A 900 ms hold there: `[display] right button at (265, 247)`, and no second click.
  3. Two fingers 40 px apart, moved down 120 px together over counter's content: `[counter] wheel N at ...`.
  4. One finger dragged on the terminal: the press where it touched, `left button at (600, 500)`.
  5. A line typed afterwards runs.
  - The device is the virtio-mmio one, not `virtio-multitouch-pci` as first suggested: hid drives virtio-mmio input devices only.

## Bugs

None found in the patch. The review, against `origin/touch-1`, checked:
- `Slots`' `scale` clamps a degenerate or missing range, so no division by zero;
- a bad slot is dropped;
- the keyboard check still comes first;
- the only matches on `Kind` in hid are the name and a `matches!`.

## How I checked it

- `cargo test` in `virtio`: 32 passed. The `kind()` test has 5 new cases:
  - MT with slots, with and without ABS_X/Y: Touchscreen;
  - MT without slots, with ABS_X/Y: Tablet;
  - MT without slots or ABS_X/Y: Other;
  - slots without Y: Other.
- `cargo check --release --bins` for x86_64 and AArch64: clean. Clippy: nothing new in the lines changed.
- `qmp-type.py` parses. `make -n aarch64-touch-test` gives the expected commands.

## Boot tests: for the night

(No night test on 2026-12-10.)

1. `make aarch64-touch-test`. The checks are the steps above. If a gesture's log line differs from what `gui::gesture` and the display do as I read them, the pattern changes, not the gesture.

## Left

- **USB touchscreens** (usbhid), on a branch of their own on `usbnet-1` with `touch-1` merged in. usbhid's report devices are on `usb-hid-report-1`/`usbnet-1`, not on `touch-1`. The work there:
  - `hid::report::touchpad()`, not `absolute()`;
  - each contact scaled by its field's logical range;
  - fingers collected until the report's contact count, for hybrid devices;
  - sent as `Touch` frames.
- The PC's virtio input over PCI (`virtio-multitouch-pci`, `virtio-tablet-pci`) is not driven by hid.

## Testing note

Host tests, done: `virtio` 32 (5 new `kind()` cases), `cargo check --bins` for both CPUs. Boot test, for the next night: `make aarch64-touch-test` (a tap, a long press, two-finger scroll and a drag on QEMU's virtio-multitouch-device).
