# Bounce keys and mouse keys (bounce-mouse-keys-1: K127's rest)

*Journal entry #1079 · MaK-WSL/desktop, 2026-12-18. On `input-1` (access-keys-1 and layouts-2 together; TheKernel 34220d4). Branch `input-2`, first commit. Kernel: two abi constants. Boot tests: none changed; not booted.*

## Why

access-keys-1 gave K127 sticky keys and slow keys and left AccessX's other two parts for later: **bounce keys**, for a finger that shakes on a key and types it twice, and **mouse keys**, for a person who cannot hold or steer a mouse but can press keys. Both are in X11's AccessX (the X Keyboard Extension's `BounceKeys`, `MouseKeys` and `MouseKeysAccel`) and in Windows (Filter Keys' bounce keys, Mouse Keys).

## What changed

- **Bounce keys, in `input::access`** (the same state machine as sticky and slow keys). A key pressed again within `delay` ticks of its own release is ignored, along with that press's repeats and its release. The default delay is 30 ticks (300 ms), the X server's default `debounce_delay`, given from memory of xkb/xkbAccessX.c's `AccessXInit`, where slow keys' 300 ms is set too.
  - **Which key is watched:** as in X, only the key let go last (X's `inactiveKey`). So a, b, a typed quickly is ordinary typing; only the same key again, with no other key let go between, is a bounce.
  - **When the window starts:** at every release of that key, the dropped ones too, so a key that chatters many times types once.
  - **Where it runs:** on the keyboard's own presses, in front of slow keys (a bounced press never starts slow keys' wait). The shortcuts (five Shift presses, the right Shift held) still count every press, as they do with slow keys.
  - **No timer:** the time is compared at the next press, so bounce keys adds no wake-up.
  - **Turning it on or off:** either way the watched key is forgotten. Turned off, a key whose press was dropped is forgotten too: its release goes on, and the keyboard ignores an up it never saw the down of.
- **Mouse keys, `input::mousekeys`** (new, pure, host-tested), as X's `keypad(pointerkeys)` and Windows' Mouse Keys:
  - 8 2 4 6 move the pointer, 7 9 1 3 the diagonals, and keys held together add up;
  - 5 clicks, + clicks twice;
  - / * - choose the left, middle or right button (X's KP_Divide, KP_Multiply, KP_Subtract: buttons 1, 2, 3);
  - 0 holds the chosen button down for a drag, and . lets go every button held so. It lets go of every one, not only the chosen one, so a person who chose another button meanwhile is never left with one stuck;
  - **Shift+Alt+NumLock** turns it on and off (Windows' Left Alt+Left Shift+Num Lock; either side here). NumLock still goes on to the keyboard. It is a key between Alt and Shift, so the layouts' Alt+Shift switch (layouts-2) does not fire. A latched Shift and Alt (sticky keys) count, because mouse keys sees the keys after sticky keys;
  - while it is on, those 15 keypad keys are taken and never reach the keyboard, so they no longer type digits. The keypad's Enter and NumLock are still keys. A key whose down was taken has its repeats and its up taken too, even after mouse keys is turned off. A keypad key held when mouse keys came on went to the keyboard, and its up does too;
  - turned off, the pointer stops and every button it held is let go.
- **The acceleration is X's** (`_XkbPtrAccelExpire`, xkb/xkbActions.c), with the X server's defaults from `XkbInitControls` (quoted from memory of the source, not looked up on this machine):
  - `mk_delay` 160 ms, `mk_interval` 40 ms (16 and 4 ticks exactly), `mk_time_to_max` 30 moves, `mk_max_speed` 30 pixels, `mk_curve` 500;
  - a press moves 1 pixel at once. After the delay the n-th move goes `ceil(30 * (n / 30) ^ 1.5)` pixels, then 30 from the 30th move on;
  - there is no floating-point `pow` here, so `Accel::speed` finds the same number exactly in integers: the least `s` with `s^2 * T^3 >= max^2 * n^3`. A host test compares it with `f64::powf` for every step;
  - a display woken late gets the moves it missed (at most a second's), added into one.
- **`display`**: every key that access lets through goes to `MouseKeys::key` before the keyboard. What mouse keys makes waits in it until `mouse_keys_flush`, which holds the pointer and is called after each KEY message, after a setting, and at each wake (`mouse_keys_tick`, which also makes the timed moves; the main loop's wait includes `MouseKeys::next`).
  - **Through the mouse's path:** the moves and buttons go through `Mouse::place` (without the mouse's own acceleration) and `pointed`, as a mouse's report or a touchscreen's gesture does. So the window manager is told `Pointer`, windows see ordinary pointer events, the screen wakes if it was off, and the system's screen (K125) keeps the pointer.
  - **The shortcut:** its change is shown as a notification and said, as sticky and slow keys' are: `Mouse keys on. Shift+Alt+NumLock turns them off.`
  - **New messages:** `abi::display::BOUNCE_KEYS` (30, one byte: ticks, 0 off) and `MOUSE_KEYS` (31, one byte 1/0), also taken as a window's Setting.
- **`shell`**: `display bouncekeys on|off|MS` (10 to 2550 ms) and `display mousekeys on|off`, both in `help display`.
- **`search`**: "bounce keys on/off" and "mouse keys on/off".
- **Kernel** (TheKernel): `abi::display::BOUNCE_KEYS` and `MOUSE_KEYS`, constants only. 30 and 31 are free on every TheKernel branch on origin (checked with `git grep` over `git branch -r`: only access-keys-1's 28 and 29 are in that range).
- **`documentation/15-graphics-desktop-and-input.md`**: a section on the four keyboard aids.

## Bugs

None found in the old code. In my own work, one test was wrong on its first run, not the code: the late-wake test expected 1 + 1 + 1 + 1 pixels for the first four timed moves. The fourth is `30 * (4 / 30) ^ 1.5 = 1.46`, rounded up to 2, as X does, so the test now expects 5.

**Mouse keys' buttons and a mouse's clobbered each other** (found after the first commit, 8ae06b1d3):

- **Evidence:** an independent review of the branch. Two cases, read from the code: (1) keypad 0 starts a drag; the mouse is nudged, and its report (buttons 0) lets the drag go; mouse keys still thinks it holds the left (`sent` = `locked` = LEFT), so 0 again sends nothing, 5 sends nothing either, and keypad clicks stay dead until `.`. (2) The left held down on the mouse, keypad 5 clicks: `Buttons(LEFT)` then `Buttons(0)` lets go the button the hand still holds.
- **Cause:** the display kept one `buttons` for the pointer. `Mouse::take` set it to the report's buttons, and `mouse_keys_flush` passed mouse keys' `Buttons(b)` as the whole set (`Mouse::place`). Each source overwrote the other's, and mouse keys' `sent` dedup then compared against a state the mouse had changed behind it.
- **Fix:** `input::mousekeys::Buttons` keeps the two shares apart: a mouse's (or touchscreen's) report sets only `device`, mouse keys' events only `keys`; the buttons windows see are the two OR-ed, and a button is said to go down (`[display] left button at`) only when that OR changes - so a keypad click of a button the mouse holds makes no release and no second press. The display's `Mouse` holds a `Buttons` (`take` and `place` set the device's share, the new `Mouse::keys` the keys'); a mouse keys move keeps its own share. `sent` stays: only mouse keys' own events change its share now, so it cannot go stale. Turned off, mouse keys lets go only its own buttons.
- **Also:** Shift+Alt+NumLock now logs `[display] mouse keys on/off`, as `set_mouse_keys` does (the review's minor point: the shortcut showed a notification but left no log line).
- **Proof:** 4 new `mousekeys::tests`: the drag survives a mouse report with no buttons, and `.`, 5 and 0 work after it; a keypad click of the left while the mouse holds it neither releases nor presses again, and a right click meanwhile goes down and up with the left still held; turning off lets go only the keys' button; `Buttons` reports what went down from either side.

## Tests

- `cd input && cargo test`: 182 pass (178 before the buttons fix), 18 of them new - the 4 of the buttons fix in Bugs.
  - **`access::tests`, 3 new:**
    - a press 100 ms after the release is dropped with its repeats and its up; the window starts again from that up; a press 300 ms after the last release counts; another key let go between makes it typing; a different key soon after is never a bounce; no timer is armed;
    - off, a key typed twice quickly is typed twice; turned on after a release, that release does not count; turned off while a bounced key is down, its up goes through; 0 is off;
    - with slow keys, a bounced press never waits; with sticky keys, a bouncing Shift latches and does not lock.
  - **`mousekeys::tests`, 11 new:**
    - off, nothing is taken (every keypad key, NumLock, Enter);
    - Shift+Alt+NumLock turns it on and off, NumLock's repeats do not toggle again, the right Shift and Alt work too, and NumLock alone or with Shift only does nothing;
    - the 15 keys are taken, and Enter, NumLock and the top row's 8 are not;
    - one pixel at once, nothing before 160 ms, then X's speeds (1, 6 at the 10th move, 17 at the 20th, 29 at the 29th, then 30), never slowing, and stopping when let go;
    - every step equals X's floating-point formula;
    - diagonals; 8 and 6 held together; a second key neither restarts the acceleration nor moves at once; opposite keys cancel without an event;
    - a late wake catches up, at most a second's worth;
    - 5, +, / * - and the button they choose;
    - 0 holds for a drag, a held button's click changes nothing, and . lets every held button go;
    - turned off, it stops, lets go, and still takes the ups it owes, and a key held when it came on is not taken;
    - a held key's repeats are taken and move nothing.
- **Mutations:**
  - bounce keys' window check made never true: the 3 bounce tests fail;
  - the curve's `count^3` turned into `count^2 * T`: 4 mouse keys tests fail.
- **Builds:**
  - `cargo check --release` of `display`, `shell`, `search` and `settings` for x86_64 and aarch64-unknown-none (`user`, its own target directory): no errors, no warnings;
  - kernel: abi tests 91 pass; `cargo check --release` for x86_64 and aarch64-unknown-none-softfloat: no errors, no warnings.
- Not booted (no QEMU in this session).

## What is still missing

- **Not kept across a restart or login,** like sticky and slow keys (access-keys-1's proposal for settingsd stands: `access.bounce-keys` in ms, `access.mouse-keys` on/off).
- **No setting for mouse keys' acceleration** (X's `xkbset ma`): `Accel` is a value, so a display message could set it later.
- ~~A real mouse's report replaces the buttons that mouse keys' 0 holds~~ - fixed (Bugs): the display keeps a mouse's and mouse keys' buttons apart, as X does.
- **On the system's screen (K125), the keypad's digits are mouse keys' while it is on.** The top row's digits still type a password. Windows has the same rule, with an option to use mouse keys only while NumLock is on; there is no such option here.
- **No mouse keys indicator in the panel** (Windows shows a tray icon), nor a sound for bounced keys (X can beep).

## The goals

| Goal | Kept, and how |
|---|---|
| The microkernel's line | Nothing in the kernel but two message numbers: the state machines are the display's `input` crate, in user space |
| Correctness | Pure state machines with the time passed in, tested on the host; X's curve checked step by step against its floating-point formula; off by default with a test that nothing changes |
| Security | Nothing new in who may set them (the display's messages and Settings, as the other aids) |
| Speed | Off: one bit test and a few compares per key. Bounce keys arms no timer; mouse keys wakes the display only while a direction key is held (every 40 ms, as X) |

## Testing note

- Ordinary boots: no matched line changes. Both aids are off by default, and off they take no key. The tests never press Shift+Alt+NumLock, nor type a key twice within 300 ms with bounce keys on (it is never on).
- By hand:
  - `display bouncekeys on`, then tap a key twice quickly: one character; again after a third of a second: two;
  - `display mousekeys on` (or Shift+Alt+NumLock: a notification "Mouse keys on"), then hold keypad 6: the pointer creeps right, then speeds up to 30 pixels a move in about 1.4 s;
  - keypad 5 over a window clicks it (`[display] left button at (x, y)`); - then 5 right-clicks; 0, then 6, then . drags;
  - `display mousekeys off`: the keypad types digits again;
  - keypad 0, then nudge the mouse: the drag goes on; `.` ends it, and 5 clicks again. Hold the left on the mouse and press keypad 5: the left stays down.
