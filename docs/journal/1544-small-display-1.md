# small-display-1 (K231, K232, K285, K127): what was left of four desktop items - the pinch, a touchscreen on its own monitor, each keyboard driver's keys kept apart, a key held across kbd's restart booted

*Journal entry · TheJat-WSL, 2026-12-26. Branch `small-display-1` in TheTaaJ and TheKernel, from stack-night-1 caa700246 (TheKernel cc28ac6). TheTaaJ: `gui::gesture` and its tests, `input::keyboard` (`DriverKeys`), `taaj::keys`, the display, kbd, hid, usbhid, btd, chapter 15, the rows of K231, K232, K285 and K127. TheKernel: `abi::display` (KEY with its driver), qemu-boot.sh (`hold:` and `letgo:`), gui-test.sh, touch-test.sh.*

## Before building: what was there (no rework)

Each row was read in full, its journals, and every branch named for it (`git branch -r`, `merge-base --is-ancestor` with this base). Every branch named in the four rows is already in stack-night-1: access-keys-1, btd-keys-up-1, desktop-k232-1, desktop-k232-2, desktop-k232-2-fix, desktop-m8-2, k232-design-1, k234-k232-rest-1, k285-1. No commit outside stack-night-1 names any of the four items except old mail and row commits.

- **K231** (row: "Done but subpixel text and its setting"): **already built**, on m8-small-1 (TheJat-WSL, 2026-12-25, journal `1494-m8-small-1.md`), which is in stack-night-1: `gui::subpixel`, `desktop.text` grey/rgb/bgr, `ttf::Render.bgr`, the display's SUBPIXEL message (33), every window told (`Event::Subpixel`), the settings window's Text row, gui64-test turning it to BGR and back. The row was never updated. Nothing to build; the row now says so.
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

**The pinch.** Two fingers apart or together (`gui::gesture`): a step of zoom for each 80 pixels their distance changes (`Thresholds::pinch`), in when they move apart. The distance is measured, not one axis (an integer square root; the display has no float). `Pointing` has a `zoom` field for the steps. A touch is a scroll or a pinch (`Two`: undecided, scroll, pinch): undecided until the middle has moved a scroll's step (40) or the distance a pinch's (80), then whichever moved more in pixels - so two fingers scrolling never drift apart into a zoom, nor does a pinch scroll, and a pinch with a thumb held still (the middle moving half as far as the distance) is a pinch (Bugs, 3). The two fingers that began it are followed by number (Bugs, 4). The display applies the steps to its zoom (K127's `display zoom`, 1x to 3x) round the pointer, which the gesture put between the fingers.

The zoom is the display's, not the window's. A window-level zoom (Ctrl+wheel, as browsers take it) needs a window event that carries it, and the toolkit cannot draw at another size yet (Not done); the display's zoom works for every window now.

**A touchscreen on its own monitor.** With two or more monitors the touchscreen's range used to cover the whole desktop, so a laptop's touchscreen beside an external monitor put the pointer across both. Now (`gesture::on_monitor`, the display's `touch_part`) it covers the first monitor's part of the desktop - output 0, the GPU's first scanout, a laptop's own panel, or with it off the first left - the same monitor the zoom magnifies. With one monitor nothing changes.

**A touch while zoomed** lands on what the magnified monitor shows under the finger (`gesture::through_zoom`: the view's corner plus the place on the monitor divided by the zoom), not on the desktop's point at the finger (Bugs, 5). The view is held still (`gesture::Frozen`, Bugs, 6 and 7): taken when a touch's first report is mapped with none held, used for every report and for drawing the zoom, kept after the last lift (the next touch maps through what is on the screen), let go when a mouse or mouse keys move the pointer, or the zoom or the monitors change - then the zoom follows the pointer again; a pinch that changes the zoom holds the new zoom's view, round the pinch.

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
3. **A pinch with a thumb held still always scrolled (found in the independent review).**
   - Evidence: one finger still and the other moving up or down: the middle moves half as far as the distance, so a scroll's step (40) and a pinch's (80) passed in the same frame, and the first version took a scroll whenever both did.
   - Cause: the touch was decided by which threshold passed first, scroll first on a tie; weighing by the steps (40 against 80) ties too.
   - Fix: undecided until either passes its step, then whichever moved more in pixels.
   - Proof: `a_pinch_with_a_thumb_held_still_zooms_and_does_not_scroll` (zoom in, then out, no wheel; it fails on the first version).
4. **A third finger, or a frame listing the two in another order, moved the pinch (found in the review).**
   - Evidence: the spread and the middle were taken from the frame's first two fingers, whoever they were.
   - Fix: the two fingers' numbers kept from the touch's start (`Scrolling::ids`); the touch ends when one of those two lifts.
   - Proof: `a_third_finger_or_the_fingers_reordered_change_nothing`.
5. **A tap while zoomed landed beside what was under the finger (found in the review).**
   - Evidence: after a pinch to 2x, a touch put the pointer at the finger's place on the desktop, while the monitor showed a magnified piece of it.
   - Fix: `gesture::through_zoom` through the zoom's view; `touch_part` now takes the first monitor, the one `zoom_view` magnifies (it had taken `output(0)` first, the same monitor whenever output 0 is on, but said another way).
   - Proof: `a_touch_while_zoomed_lands_on_what_is_shown_under_it` (zoom 2 and 3, a monitor from x 1920, a part below the top, zoom 1 unchanged).
6. **Bug 5's fix moved the view under the finger (found in the re-review).**
   - Evidence: each report was mapped through `zoom_view`, which centres on the pointer, and each report moves the pointer to the mapped point. At zoom 2 on a 1280-wide monitor with the pointer at 640, a tap at x 1000 hovered at 820, pressed at 1000 and let go at 1140: the click in the wrong place, and a small drag.
   - Fix: `gesture::Frozen` - the view's corner taken once per touch and every report of it mapped through it; `zoom_view` draws from it while held, so touch moves do not recentre the magnifier; a pinch that changes the zoom lets go and holds the new zoom's view, round the pinch; let go at the touch's end, and at a touch's start (`Gestures::touching`).
   - Proof (with Bug 7's change): `a_tap_while_zoomed_hovers_presses_and_lets_go_at_one_point` (the display's loop as display.rs runs it: hover, press and release at (820, 280); the first version's press elsewhere), `a_finger_held_while_zoomed_does_not_creep` (a long press's every report at one point; the next touch's view round the pointer then), `a_held_view_is_for_its_zoom_only`, `touching_is_from_the_first_finger_to_the_last_lift`.

7. **The magnifier jumped at every last lift (found in the third review).**
   - Evidence: Bug 6's fix let the view go after the touch's last frame; the frame's drawing then centred the zoom on the tapped point, so after an off-centre tap at 2x the picture slid by up to half a view.
   - Fix: the view stays held after the lift. The display lets it go only when another device moves the pointer (a mouse's report, mouse keys), or the zoom or the monitors change (`touch_view_release`); the next touch maps through the held view, what the screen shows. The same covers a touch whose end never came (hid restarted mid-touch): nothing is let go at a touch's start any more. A pinch still re-takes the view: `set_zoom` lets go, then the new zoom's view is held round the pinch. The long press is unchanged.
   - Proof: `after_a_tap_the_view_stays_until_another_device_moves_the_pointer` (the origin after an off-centre tap is the one the tap went through, not one round the tapped point; let go, the next mapping is round the pointer); `a_finger_held_while_zoomed_does_not_creep` now checks that a second touch maps through the view on the screen; mutant "let go after each report" caught.

## Tests

- `cd input && cargo test --release`: the two new keyboard tests and every other keyboard test pass. The `ime` tests that read `build/ipadic.imewords` fail in this worktree because that file is not built here (`make ipadic-words`); they do not touch this branch's code.
- `cd gui && cargo test --release --test gesture` (the `--test gesture` is needed: a plain name filter runs 0 of them): 20 pass, 12 new (`after_a_tap_the_view_stays_until_another_device_moves_the_pointer`, `a_tap_while_zoomed_hovers_presses_and_lets_go_at_one_point`, `a_finger_held_while_zoomed_does_not_creep`, `a_held_view_is_for_its_zoom_only`, `touching_is_from_the_first_finger_to_the_last_lift`, `two_fingers_apart_zoom_in_and_together_zoom_out`, `a_pinch_on_a_diagonal_is_its_distance`, `a_scroll_never_turns_into_a_pinch_nor_a_pinch_into_a_scroll`, `a_touchscreen_touches_its_own_monitor`, and after the review `a_pinch_with_a_thumb_held_still_zooms_and_does_not_scroll`, `a_third_finger_or_the_fingers_reordered_change_nothing`, `a_touch_while_zoomed_lands_on_what_is_shown_under_it`).
- `cd kernel/abi && cargo test --release`: 141 pass, 1 new.
- **11 hand mutants**, each applied alone and restored, all caught:
  - `DriverKeys`: another driver's hold ignored on let-go; source 0 not every driver's; `is_down` as "all drivers" not "any"; let-go not forgetting; a key stored under another driver's number;
  - gestures: a scroll taken for a pinch; the pinch's base not moved after a step; the pinch's sign reversed; the distance on one axis only; `on_monitor` without the monitor's left edge; the touch's kind never kept.
- **10 more after the review**, all caught (one, the part's top ignored, first survived: a test with a part below the top was added): the decision reversed; decided only when both pass; the pinch weighed against the steps (the old tie); the fingers by place, not number; the second finger's number lost; the kind never kept; `through_zoom`'s x not divided, zoom 2 not mapped, the part's left or top ignored.
- **6 more for `Frozen`** after the re-review, all caught (one, `touching` always true, first survived: `touching_is_from_the_first_finger_to_the_last_lift` added): the held view never used; held for any zoom; zoom 1 held; release doing nothing; the fresh view never held.
- **After the third review**, the six `Frozen` mutants again (the `touching` one dropped: the display no longer lets go at a touch's start), one new - let go after each report (the jump) - all caught.
- `make idl` and `make idl-check` after idl/display.idl's Key described the five-byte form (Design: `Key::decode` keeps the four-byte layout).
- `make user64`: built, no warnings.
- Boots: in the Testing note.

## Not done

- **Panning by touch while zoomed** (from the last independent review): the held view now moves only with the mouse, mouse keys, a relayout or a zoom change, so on a touch-only machine at 2x or 3x a tap no longer pans; a pinch out and back in re-centres. A one-finger pan or an edge-scroll while zoomed is the follow-up.

- **K232, the toolkit (`App`) drawing at scale.** `App` would answer `Event::Scale` and draw every widget, its fonts and its layout `s` times bigger. The widgets lay out in pixels and the toolkit's interface is locked (K275), so drawing at scale means every widget's sizes and the glyphs' sizes going through a scale - more than a day, and in the toolkit every application uses. Until then the display enlarges `App` windows on a doubled monitor, as before.
- **K232, a monitor removed from between two others.** The GPU's driver already keeps each monitor on its own scanout (k217-kms-2's `scanout_numbers`). What is left is the display: `Monitor::output` is a monitor's place among the enabled outputs, not its scanout, so with scanout 1 of 0-2 pulled out, the scale chosen for output 1 and the windows on it pass to scanout 2's monitor. The fix is the scanout's number in the layout and in `rehome`, in the display's GPU and layout code, which k229-blend-2 and k233-popup-1 are changing now: left until they merge, to avoid a three-way conflict in display.rs.
- **K232, which monitor a touchscreen is on, by hand.** It is output 0 now. A machine whose touchscreen is a second, USB monitor needs a choice (`display touch OUTPUT`, a new display message), or a match of the touchscreen's USB device to its monitor's EDID.
- **K232, a window-level pinch** (Ctrl+wheel to the window under the fingers): needs a window event; see K232's pinch above.
- **K285, a boot of two keyboards** (PS/2 and USB) with a key held on one while the other's driver restarts: host-tested only.
- **K285, a modifier held across a restart with sticky keys on** comes back latched: the let-go's up goes through sticky keys as a real up does, and a modifier let go alone is latched. This was so before this branch (k285-1); the up is true to what sticky keys means, but a user who held Shift through a restart then finds it latched for one key.
- **K285, `protocols::display::Key::decode`** takes the four-byte form only. idl/display.idl's Key says the fifth byte; growing the layout would change display's released version 1 (`idl/abi.lock`), and nothing decodes KEY through it - the display reads KEY's bytes itself.
- **K231 and K127:** nothing of the rows. m8-small-1's own polish stays where it was: V-RGB panels and gamma for LCD text (a real panel to judge), icons for the latch letters, the latches said on demand.

## The goals

- A key does what the fingers do, on every keyboard, whatever restarts underneath, and a restart of one keyboard's driver touches only its own keys.
- A touchscreen does what phones and laptops have taught people: two fingers pinch, and a touch lands on the panel that was touched.

## Testing note

Booted here (x86_64 under KVM, AArch64 under TCG, a loaded shared machine, each run alone in this worktree), all passed:
- `cd gui && cargo test --release --test gesture` is how to run the gesture tests (a plain filter runs none).
- `make gui64-test` (K285): `[kbd] F12: simulating a driver bug - reading address 0`, then `[display] a keyboard's driver started: 2 keys held let go` (Shift, held by QMP's down alone, and F12), then `[shell] line: "echo held"` - small letters, Shift no longer down. The rest of gui64-test as before (subpixel text and sticky keys' latches from m8-small-1 included).
- `make aarch64-touch-test` (K232, and hid's five-byte keys): `[display] zoom 2`, `zoom 3` as two fingers move apart, `zoom 2`, `zoom 1` as they come together; the tap, long press, scroll and drag as before.
- `make screen64-test`, `make monitors64-test` (two monitors, scales per monitor, unchanged by the touch mapping), `make usbtwo64-test` (usbhid's start and keys in the five-byte form).
- `make quickboot64-test`: the boot for use reached the shell in 1.845 s.

- **After the review's fixes** (Bugs 3-5, the idl and abi comments), booted again, all passed: `make aarch64-touch-test` (`[display] zoom 2`, `3`, `2`, `1` as before, now through the ids and the new decision), `make gui64-test` (`2 keys held let go`, `[shell] line: "echo held"`), `make quickboot64-test` (the shell in 1.350 s).

- **After the re-review's fix** (Bugs 6, the held view), booted again, all passed: `make aarch64-touch-test` (zoom 2, 3, 2, 1, the pinch now holding and re-taking the view), `make gui64-test` (`2 keys held let go`, `"echo held"`), `make quickboot64-test` (the shell in 3.218 s).

- **After the third review's fix** (Bug 7, the view kept after the lift), booted again, all passed: `make aarch64-touch-test` (the long press's right click at (265, 247), the drag, zoom 2, 3, 2, 1), `make gui64-test` (`2 keys held let go`, `"echo held"`), `make quickboot64-test` (the shell in 1.563 s).

Not booted: btd's keys (no Bluetooth keyboard boot types through btd in these tests; it shares `taaj::keys::Out` with the three above), two keyboards with a key held on one across the other's restart (host-tested), a touchscreen with two monitors (QEMU's multitouch device is on AArch64, whose ramfb is one screen; host-tested).

Do not run two `make *-test` at once in one tree (each make writes build/image64.iso again).

By hand:

| Do | You should see |
|---|---|
| `make run64`, hold a letter, press F12 while holding it, let both go while kbd restarts | nothing repeats; `[display] a keyboard's driver started: 2 keys held let go` |
| With a USB keyboard too (`-device usb-kbd`): hold Shift on the PS/2 keyboard, `kill` usbhid's process | Shift still held: typing on the PS/2 keyboard gives capitals until Shift is let go |
| A touchscreen (QEMU's `virtio-multitouch-device`, as aarch64-touch-test boots, or `virtio-multitouch-pci`): two fingers apart, then together | the desktop zooms in round them (2x, 3x), then back out; two fingers moving up or down together scroll and never zoom |
| Two monitors and a touchscreen | a touch at the screen's right edge lands at the right edge of the first monitor, not of the second |

Reviewed: the whole diff of both repositories was read as a reviewer would, before each commit - the five-byte KEY's driver number bounded before use (`key_of` refuses one past KEY_SOURCES; `DriverKeys::key` and `let_go` take `get_mut`, never index), a key held on two drivers kept down on one's restart, the four-byte KEYS_UP still letting go of every driver's keys, the early-key keeper keeping the number in order, the pinch's distance in i64 (no overflow for any i32 finger), the zoom clamped 1 to 3 and set only when it changes, `on_monitor`'s sums saturating, `touch_part` with output 0 off and with one monitor. Found: the first pinch test's expected count was mine wrong (three steps out, not two) - the code was right. Then an independent reviewer read the branch: no blocking bugs; Bugs 3-5 (a thumb-anchored pinch scrolling, a third finger moving the pinch, taps while zoomed), the idl's Key, the abi comment on old displays, an unused `mark=` in qemu-boot.sh, the `--test gesture` hand-over and the latched Shift note - all fixed or written here, in new commits. A re-review found Bug 6 (the view moving under the finger), fixed with a test of the display's loop; a third found Bug 7 (the magnifier jumping at the last lift), fixed by keeping the view until another device moves the pointer. No capability or authority changes: the drivers send on the channels they had.
