# touch-1: a touchscreen's gestures (K232)

*Journal entry #NNN · MaK-WSL/desktop (Track F, 2026-12-11: development only). Stacked on `ime-4`. Boot tests: for a night test, once a driver sends the frames (below).*

## What was missing

K232 asks for touch screens and gestures. Every branch, the mailbox and docs/items were searched first. There had been no touch work, but Track E's `usb-hid-report-1` (TheTaaJ 18f991f31, on `devices-input-1`) already drives USB tablets and touchscreens as **absolute pointers**: one finger at most, no gestures. virtio's multitouch device (QEMU's `virtio-multitouch-pci`) is not driven at all: `hid` takes it for a device of no kind, since it says ABS_MT_POSITION_X and _Y, not ABS_X and ABS_Y.

The coordinator split the work. The drivers (`hid.rs`, `usbhid.rs`, Track E's) report fingers in one shared form. The display decides what the fingers mean, in one place, host-tested on recorded finger sequences. Touch does not get a second pointer path: what the gestures make goes the way a mouse's report goes.

## What changed

- **`abi::display::Touch`, display message 26** (TheKernel; `idl/display.idl` `Touch`): every finger on the screen now, one frame. Each finger is five bytes: the driver's number for it (the same while it is down), then x and y as u16 on 0..=0x7FFF, the absolute pointer's range. At most `TOUCH_MAX` (10) fingers; no finger at all means the touch has ended. `from_message` refuses broken fingers, more than ten, positions out of range and a number given twice. 25 was not used: it is `DIRECTORY` on another branch.
- **`input::touch::Slots`** (new, host-tested): Linux's multitouch protocol B, the events virtio's multitouch device sends (ABS_MT_SLOT, ABS_MT_TRACKING_ID, ABS_MT_POSITION_X and _Y), turned into those frames: a frame at each SYN_REPORT that changed something, the slot as the finger's number, positions scaled from the device's own ranges and clamped. A slot past the ten kept, or a negative one, is dropped. It lives in `input` (this lane's) so that `hid` only has to feed it.
- **`gui::gesture`** (new, host-tested, `gui/tests/gesture.rs`): what the fingers mean.
  - **One finger** moves the pointer to it. A tap is lifting it again within `slop` of where it touched: a left click where it first touched, whatever it wobbled. Moving past `slop` makes a drag: the left button goes down where it touched (so what is dragged is what was touched), the pointer follows, and lifting brings the button up.
  - **Held still** for `long_press_ms`: a right click there. Nothing more happens until every finger lifts.
  - **Two fingers** scroll: one wheel click for each `scroll` pixels their middle moves, the content following the fingers. The pointer stays between the fingers, so the window under them is the one scrolled.
  - **A second finger during a drag** is ignored; the drag ends when its own finger lifts.
  - **The thresholds** are all in one `Thresholds`, `THRESHOLDS`: slop 12 px, long press 600 ms, a click every 40 px. They are given to `Gestures::new`, and a test plays the same recording with other thresholds.
- **The display** (`user/src/bin/display.rs`):
  - A `Touch` message is put into pixels with the absolute pointer's scaling, then goes through `Gestures`. Each report the gestures make goes to `Mouse::place`, then to `pointed`.
  - `pointed` is the code a mouse's report always ran (the drag label, the trusted screen, the window manager's report, the wheel), moved out of `take` into a function of its own, so touch and mice share it. `Mouse::take` and `Mouse::place` share `press`, the buttons' line in the log.
  - A long press needs a wake-up with no message: the loop's due time includes `touch_due`, and `touch_tick` runs each time the loop wakes.
- **For Track E** (not in this branch, their files; Track E reviewed it and applies it on `touch-2`, on this branch, with one change: a device is a touchscreen only if it also says ABS_MT_SLOT - Linux's protocol B. A protocol-A device stays a tablet, since `Slots` would merge its fingers): `hid` drives virtio's multitouch device. `virtio::input::Kind::Touchscreen` when ABS_MT_POSITION_X and _Y are there, checked before the tablet. Then `input::touch::Slots` built from the device's ranges for those axes, and each frame sent on the display channel instead of pointer reports. The change was built here (`make user64`) and sent to them as a patch through the coordinator, then taken out of this branch. `usbhid` would do the same for a USB touchscreen's descriptor (the `hid` crate's `touchpad()` already reads its fingers), so a USB touchscreen gets gestures as well, not only one absolute finger.

## Bugs

The host tests were written from the recordings before the display was wired, and passed as written. One mistake was found later, in this journal rather than in the code:

1. **A high-DPI limit that was not one** (found when the coordinator offered "the high-DPI threshold scaling" as the next item).
   - **Evidence:** the first push's Limits said the thresholds were in screen pixels, half as far under the finger on a 4K screen at scale 2. But the display hands the gestures `self.screen.desktop()`, the desktop's size, which `gui::screen` has already divided by each screen's scale (3840x2160 at scale 2 is a 1920x1080 desktop).
   - **Cause:** the scaling is done where the desktop is made, not where it is used. The journal was written from the name `desktop()` without following it into `gui::screen`.
   - **Fix:** the mapping of a finger to the desktop moved out of the display into `gui::gesture::on_desktop`, the same arithmetic as the absolute pointer's, where it can be tested. Its comment says why nothing more is needed for high-DPI. The limit was rewritten to say what is really left: a monitor's physical size.
   - **Proof:** `the_thresholds_are_the_same_under_the_finger_at_any_dpi`: full HD and 4K at scale 2 give the same desktop, the same pixel for the same touch at the corners and the middle, and a move past the slop on one is past it on the other.

## Limits

- **No driver sends the frames yet:** the display takes them and the gestures are tested, but nothing reaches them on a booted system until Track E's change is in. The boot check comes with it (below).
- **The thresholds follow the scale, not the screen's real size:** they are in the desktop's pixels (bug 1), so a 4K screen at scale 2 and a full-HD one get the same distances under the finger. Two full-HD screens of different sizes (13 and 24 inches) still get the same pixels, so different millimetres: the display does not know a monitor's size yet (EDID's millimetres would tell it).
- **No horizontal scrolling:** the pointer report's wheel is vertical only. **No pinch to zoom** and no edge swipes: the desktop has nothing for them yet.
- **A finger lifted and another touched within one frame** in the same slot looks like one finger that jumped. A driver that reuses slots that fast is rare, and the frame carries no tracking number to tell them apart.

## Testing note

- Host:
  - `abi`: `a_touch_message_goes_there_and_back` (63 tests);
  - `input`: `touch::fingers_come_move_and_go_as_frames` and `a_slot_past_the_kept_ones_and_strange_values_harm_nothing` (110);
  - `gui`: `tests/gesture.rs`, 7 recordings (tap, drag, long press, a long press seen only at the next frame, scrolling both ways, two fingers at once, a second finger in a drag, other thresholds) (181 + 8, with `on_desktop` at full HD and 4K);
  - `protocols` (41), `make idl idl-check user64 unsafe-check`.
- **For a night test, after Track E's change:** boot with `-device virtio-multitouch-pci` and send touches with QMP's `input-send-event` (`mtt` events: begin, update, end, slot, tracking id, x, y). A tap on a window's button must log `[display] left button at`. Held 700 ms, it must log `right button`. Two fingers moved over the terminal must scroll it.
