# small-display-1 (K231, K232, K285, K127): what was left of four desktop items - the pinch, a touchscreen on its own monitor, each keyboard driver's keys kept apart, a key held across kbd's restart booted

*Journal entry · TheJat-WSL, 2026-12-26. Branch `small-display-1` in TheTaaJ and TheKernel, from stack-night-1 caa700246 (TheKernel cc28ac6). TheTaaJ: `gui::gesture` and its tests, `input::keyboard` (`DriverKeys`), `taaj::keys`, the display, kbd, hid, usbhid, btd, chapter 15, the rows of K231, K232, K285 and K127. TheKernel: `abi::display` (KEY with its driver), qemu-boot.sh (`hold:` and `letgo:`), gui-test.sh, touch-test.sh.*

## Before building: what was there (no rework)

Each row was read in full, its journals, and every branch named for it (`git branch -r`, `merge-base --is-ancestor` with this base). Every branch named in the four rows is already in stack-night-1: access-keys-1, btd-keys-up-1, desktop-k232-1, desktop-k232-2, desktop-k232-2-fix, desktop-m8-2, k232-design-1, k234-k232-rest-1, k285-1. No commit outside stack-night-1 names any of the four items except old mail and row commits.

- **K231** (row: "Done but subpixel text and its setting"): **already built**, on m8-small-1 (TheJat-WSL, 2026-12-25, journal `NNN-m8-small-1.md`), which is in stack-night-1: `gui::subpixel`, `desktop.text` grey/rgb/bgr, `ttf::Render.bgr`, the display's SUBPIXEL message (33), every window told (`Event::Subpixel`), the settings window's Text row, gui64-test turning it to BGR and back. The row was never updated. Nothing to build; the row now says so.
- **K127** (row left: "voice settings, indicators and spoken latches, mouse keys' acceleration setting"): **already built**, on the same m8-small-1: the Voice page in settings (`speech.rate`, `speech.pitch`, `speech.volume`), sticky keys' latches in the panel and said, `display mousekeys speed N` kept in `desktop.access`, all checked by gui64-test. Nothing to build; the row now says so.
- **K285** (left: "a boot test holding a key across a restart; KEY carrying its driver"): k285-1 (entry 1243) and btd-keys-up-1 (entry 1317) are merged; both name these two as not done. Built here.
- **K232** (left after k234-k232-rest-1: "the toolkit drawing at scale, a monitor removed from between two others, touch per monitor, pinch"): `gui::gesture` had tap, drag, long press and two-finger scroll, mapped across the whole desktop; nothing for a pinch or for a touchscreen on one monitor. Pinch and touch per monitor are built here; the other two are under Not done, with why.

## K285: KEY carrying its driver, and a key held across kbd's restart

**Why.** k285-1 made the display let go of every key a driver said is down when a keyboard driver starts (KEYS_UP). KEY carried no driver, so a USB keyboard's driver restarting let go of a key held on the PS/2 keyboard too, and the other way round (k285-1's "What it cannot do", btd-keys-up-1's Not done). And no boot had held a key across a restart: QEMU's `sendkey` sends the up itself.

**What changed:**
- **`abi::display`** (TheKernel): KEY's five-byte form, the four bytes as before and then the driver's number: `key_from_message`, `keys_up_from_message`, `KEY_FROM_SIZE` (5), `KEY_FROM_PS2` (1), `KEY_FROM_VIRTIO` (2), `KEY_FROM_USB` (3), `KEY_FROM_BLUETOOTH` (4), `KEY_SOURCES` (5, with 0 for "no driver named"). One number per driver process, however many keyboards it drives: a restart is the process's. The four-byte forms are unchanged and mean driver 0.
- **`taaj::keys::Out::new`** takes the driver's number; kbd, hid, usbhid and btd pass theirs, and every key and the start's KEYS_UP carry it.
- **`input::keyboard::DriverKeys`**: a `KeysDown` per driver number. `let_go(source)` forgets that driver's keys and gives up only the ones no other driver also holds (the display has one state per code, so a key held on two keyboards stays down while the other still holds it). Source 0, a KEYS_UP that names no driver, lets go of every driver's keys, as k285-1 did.
- **The display** reads both forms in one place (`key_of`): a five-byte KEY whose number is past the last is refused, as a down byte past 1 that is not KEYS_UP already was. The early-key keeper (before INFO) keeps the number with each key. `keys_up(source)` sends the ups through the same path as before (`key_through`: sticky and slow keys, mouse keys, the keyboard, the window that heard the down).
- **A boot holding a key** (gui64-test, the PC only): `hold:shift` (Shift's down alone, a new qemu-boot.sh token through QMP's `input-send-event`), then F12, which crashes kbd on purpose, so the ups of both are lost. The new kbd's KEYS_UP must let go of both (`[display] a keyboard's driver started: 2 keys held let go`), and the next line must be typed in small letters (`[shell] line: "echo held"`, not "ECHO HELD"). `letgo:shift` at the end sends Shift's up for QEMU's own record.

## K232: the pinch, and a touchscreen on its own monitor

**The pinch.** Two fingers apart or together (`gui::gesture`): a step of zoom for each 80 pixels their distance changes (`Thresholds::pinch`), in when they move apart. The distance is measured, not one axis (an integer square root; the display has no float). `Pointing` has a `zoom` field for the steps. A touch is a scroll or a pinch, whichever its fingers do first (`Two`: undecided, scroll, pinch), so two fingers scrolling never drift apart into a zoom, nor does a pinch scroll. The display applies the steps to its zoom (K127's `display zoom`, 1x to 3x) round the pointer, which the gesture put between the fingers.

The zoom is the display's, not the window's. A window-level zoom (Ctrl+wheel, as browsers take it) needs a window event that carries it, and the toolkit cannot draw at another size yet (Not done); the display's zoom works for every window now.

**A touchscreen on its own monitor.** With two or more monitors the touchscreen's range used to cover the whole desktop, so a laptop's touchscreen beside an external monitor put the pointer across both. Now (`gesture::on_monitor`, the display's `touch_part`) it covers output 0's part of the desktop, the GPU's first scanout, a laptop's own panel; with output 0 off, the first monitor left. With one monitor nothing changes.

## Bugs

1. **A restart of one keyboard's driver let go of keys held on another keyboard (K285).**
   - Evidence: k285-1's Design, "What it cannot do", and btd-keys-up-1's Not done: KEY carried no driver, so KEYS_UP let go of every driver's keys.
   - Cause: the display could not tell which driver a key came from.
   - Fix: KEY's five-byte form with the driver's number; `DriverKeys` keeps each driver's keys apart.
   - Proof: `a_drivers_restart_lets_go_of_its_own_keys_only` (USB's restart lets go of USB's J, not PS/2's A; Shift held on both stays down; a number past the last keeps nothing and lets go of nothing) and `a_restart_naming_no_driver_lets_go_of_every_drivers_keys`; abi's `a_key_from_message_is_the_key_then_its_driver`.
2. **A touchscreen with a second monitor touched both monitors (K232).**
   - Evidence: the display's `touch` mapped 0..0x7FFF across `self.screen.desktop()`, every monitor's width together.
   - Cause: touch-1 was written for one screen; desktop-k232-1 added monitors after it.
   - Fix: `gesture::on_monitor` across output 0's part.
   - Proof: `a_touchscreen_touches_its_own_monitor` (the second monitor's part from x 1920: its first and last pixel; the first monitor at the left is `on_desktop` of its size).

## Tests

- `cd input && cargo test --release`: the two new keyboard tests and every other keyboard test pass. The `ime` tests that read `build/ipadic.imewords` fail in this worktree because that file is not built here (`make ipadic-words`); they do not touch this branch's code.
- `cd gui && cargo test --release --test gesture`: 12 pass, 4 new (`two_fingers_apart_zoom_in_and_together_zoom_out`, `a_pinch_on_a_diagonal_is_its_distance`, `a_scroll_never_turns_into_a_pinch_nor_a_pinch_into_a_scroll`, `a_touchscreen_touches_its_own_monitor`).
- `cd kernel/abi && cargo test --release`: 141 pass, 1 new.
- **11 hand mutants**, each applied alone and restored, all caught:
  - `DriverKeys`: another driver's hold ignored on let-go; source 0 not every driver's; `is_down` as "all drivers" not "any"; let-go not forgetting; a key stored under another driver's number;
  - gestures: a scroll taken for a pinch; the pinch's base not moved after a step; the pinch's sign reversed; the distance on one axis only; `on_monitor` without the monitor's left edge; the touch's kind never kept.
- `make user64`: built, no warnings.
- Boots: in the Testing note.

## Not done

- **K232, the toolkit (`App`) drawing at scale.** `App` would answer `Event::Scale` and draw every widget, its fonts and its layout `s` times bigger. The widgets lay out in pixels and the toolkit's interface is locked (K275), so drawing at scale means every widget's sizes and the glyphs' sizes going through a scale - more than a day, and in the toolkit every application uses. Until then the display enlarges `App` windows on a doubled monitor, as before.
- **K232, a monitor removed from between two others.** The GPU's driver already keeps each monitor on its own scanout (k217-kms-2's `scanout_numbers`). What is left is the display: `Monitor::output` is a monitor's place among the enabled outputs, not its scanout, so with scanout 1 of 0-2 pulled out, the scale chosen for output 1 and the windows on it pass to scanout 2's monitor. The fix is the scanout's number in the layout and in `rehome`, in the display's GPU and layout code, which k229-blend-2 and k233-popup-1 are changing now: left until they merge, to avoid a three-way conflict in display.rs.
- **K232, which monitor a touchscreen is on, by hand.** It is output 0 now. A machine whose touchscreen is a second, USB monitor needs a choice (`display touch OUTPUT`, a new display message), or a match of the touchscreen's USB device to its monitor's EDID.
- **K232, a window-level pinch** (Ctrl+wheel to the window under the fingers): needs a window event; see K232's pinch above.
- **K285, a boot of two keyboards** (PS/2 and USB) with a key held on one while the other's driver restarts: host-tested only.
- **K231 and K127:** nothing of the rows. m8-small-1's own polish stays where it was: V-RGB panels and gamma for LCD text (a real panel to judge), icons for the latch letters, the latches said on demand.

## The goals

- A key does what the fingers do, on every keyboard, whatever restarts underneath, and a restart of one keyboard's driver touches only its own keys.
- A touchscreen does what phones and laptops have taught people: two fingers pinch, and a touch lands on the panel that was touched.

## Testing note

Booted here (x86_64 under KVM, AArch64 under TCG, a loaded shared machine, each run alone in this worktree), all passed:
- `make gui64-test` (K285): `[kbd] F12: simulating a driver bug - reading address 0`, then `[display] a keyboard's driver started: 2 keys held let go` (Shift, held by QMP's down alone, and F12), then `[shell] line: "echo held"` - small letters, Shift no longer down. The rest of gui64-test as before (subpixel text and sticky keys' latches from m8-small-1 included).
- `make aarch64-touch-test` (K232, and hid's five-byte keys): `[display] zoom 2`, `zoom 3` as two fingers move apart, `zoom 2`, `zoom 1` as they come together; the tap, long press, scroll and drag as before.
- `make screen64-test`, `make monitors64-test` (two monitors, scales per monitor, unchanged by the touch mapping), `make usbtwo64-test` (usbhid's start and keys in the five-byte form).
- `make quickboot64-test`: the boot for use reached the shell in 1.845 s.

Not booted: btd's keys (no Bluetooth keyboard boot types through btd in these tests; it shares `taaj::keys::Out` with the three above), two keyboards with a key held on one across the other's restart (host-tested), a touchscreen with two monitors (QEMU's multitouch device is on AArch64, whose ramfb is one screen; host-tested).

Do not run two `make *-test` at once in one tree (each make writes build/image64.iso again).

By hand:

| Do | You should see |
|---|---|
| `make run64`, hold a letter, press F12 while holding it, let both go while kbd restarts | nothing repeats; `[display] a keyboard's driver started: 2 keys held let go` |
| With a USB keyboard too (`-device usb-kbd`): hold Shift on the PS/2 keyboard, `kill` usbhid's process | Shift still held: typing on the PS/2 keyboard gives capitals until Shift is let go |
| A touchscreen (QEMU's `virtio-multitouch-device`, as aarch64-touch-test boots, or `virtio-multitouch-pci`): two fingers apart, then together | the desktop zooms in round them (2x, 3x), then back out; two fingers moving up or down together scroll and never zoom |
| Two monitors and a touchscreen | a touch at the screen's right edge lands at the right edge of the first monitor, not of the second |

Reviewed: the whole diff of both repositories was read as a reviewer would, before each commit - the five-byte KEY's driver number bounded before use (`key_of` refuses one past KEY_SOURCES; `DriverKeys::key` and `let_go` take `get_mut`, never index), a key held on two drivers kept down on one's restart, the four-byte KEYS_UP still letting go of every driver's keys, the early-key keeper keeping the number in order, the pinch's distance in i64 (no overflow for any i32 finger), the zoom clamped 1 to 3 and set only when it changes, `on_monitor`'s sums saturating, `touch_part` with output 0 off and with one monitor. Found: the first pinch test's expected count was mine wrong (three steps out, not two) - the code was right; nothing else. No capability or authority changes: the drivers send on the channels they had.
