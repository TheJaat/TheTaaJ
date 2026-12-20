# access-keys-1 (K127): sticky keys and slow keys

## Why

K127's accessibility had keys for everything the pointer does (entries 229, 239), high contrast (229, 240), the magnifier (229) and the screen reader (desktop-2, entry 352) - but nothing for people who cannot hold two keys at once (one hand, a mouth stick, a head pointer), nor for people whose fingers touch keys they did not mean to press (tremor). Every desktop has both: X11's AccessX (`StickyKeys`, `SlowKeys`, in the X Keyboard Extension), Windows' Sticky Keys and Filter Keys.

## What changed

- **`input::access`** (new, pure, host-tested): `Access`, a state machine in front of `keyboard::Keyboard`, on Linux key codes going down and up with the time passed in. Out come the keys to pass on, in order (`Out::Key`), and the shortcuts' news (`Out::StickyKeys`, `Out::SlowKeys`). Both off - the default - every event goes through unchanged, one for one, at once.
  - **Sticky keys**, as AccessX: a modifier (left/right Shift, Control, Alt, AltGr = the right Alt, Super) pressed and let go alone is *latched* - its down went on, its up is kept back until the next key that is not a modifier comes up (so that key's repeats are made with it, as X does). Pressed and let go twice: *locked*, until pressed a third time. Pressed together with another key - the ordinary chord - it comes up when let go, as always (a person who can chord loses nothing); a locked one used in a chord stays locked. Two modifiers let go together latch both (Ctrl+Shift+C one key at a time). A latch belongs to the next key pressed, not to a key already held whose own repeats come meanwhile.
  - **The choice on AccessX's "two keys pressed turn it off"** (`AX_TwoKeys`): not done. A hand slipping onto two keys would lose the feature without knowing why; it is turned off the way it was turned on.
  - **Slow keys**, as AccessX: a key counts once held `delay` ticks (default 30 = 300 ms, X's `SlowKeysDelay`); its down goes on at that moment, so the display's repeat counts its half second from the acceptance. Let go before, it was never pressed: its up is dropped too. A new key pressed while one waits takes its place (a finger rolling onto the next key). Ups of keys never seen down (down before the display started) still go through, as `Keyboard` passes them, so a Shift's up ends Shift. Turned on, the keys down then count as accepted (they were passed on).
  - **The shortcuts**, as Windows has them, watched whether the features are on or off (they are how a person who needs them turns them on without typing a command): **Shift pressed five times** in a row, each within 1 s of the last, no other key between - sticky keys on/off; **the right Shift held 8 s**, no other key meanwhile - slow keys on (300 ms) or off. They count the keyboard's own presses, before slow keys filters them. Turning sticky keys off lets go every latched or locked modifier no finger holds.
- **`display`**: every key goes through `Access` before the keyboard (`key_code`, `access_outs`); the main loop's wait includes `Access::next` (a key being accepted, the right Shift's 8 s) besides the repeat, and `repeat` asks `Access::due` first. A shortcut's change is shown as a notification and said (with the screen reader on), so a person who pressed Shift five times by chance learns what happened and how to undo it - `[display] notification: Sticky keys on. Shift pressed five times turns them off.` `notice` is split so the display's own text goes through the same `show_notice`. New messages `abi::display::STICKY_KEYS` (28, one byte 1/0) and `SLOW_KEYS` (29, one byte: ticks of 10 ms, 0 off), also taken as a window's Setting.
- **`shell`**: `display sticky on|off`, `display slowkeys on|off|MS` (10 to 2550 ms), in `help display`.
- **`search`** (the settings search): "sticky keys on/off", "slow keys on/off".
- **Kernel** (TheKernel): `abi::display::STICKY_KEYS`, `SLOW_KEYS` - constants only; 28 and 29 are free on every TheKernel branch on origin (checked).

**How accessibility options are set**, looked at first: high contrast, the reader and the rest are display messages (`abi::display::CONTRAST`, `READER`, ...) sent by the shell's `display ...`, a window's `Request::Setting` (the `settings` window, `search`) or a key (Ctrl+Alt+S); only reduce motion, the screen-off time and the volume are kept in settingsd (`desktop.*` keys, `taaj::settings::Watched`). This follows the first way. A proposal for TheJat-WSL (settingsd's keys are theirs, so not added here): keep the two in settingsd as `access.sticky-keys` (`on`/`off`) and `access.slow-keys` (ms, 0 off), read by the display through `taaj::settings::Watched` as `desktop.reduce-motion` is, so that they survive a restart and a login.

## Bugs

None found in the old code. In my own work, found by the host tests before any commit: (1) the Ctrl+Shift+C test expected the latched modifiers let go in the order they were latched; they come up in `MODIFIERS`' order - either is right (both after the key's up), the test was fixed. (2) The slow-keys toggle test held the right Shift with slow keys on and expected only the "off" news at 8 s; the Shift itself is accepted at 300 ms first (its down goes on), which is right - the test now calls `due` at the acceptance and checks the Shift's up goes through after slow keys is off.

## Tests

- `input`: 154 pass, 18 new in `access::tests`: both off passes every event unchanged (a chord, own repeats, an up never seen down, a code past KEY_MAX; no timer armed); latch; every modifier latches (AltGr and Super too); lock and unlock; a chord is not a latch (and a latched Shift used in a chord is let go); a locked one stays locked through a chord; Ctrl+Shift latched together; a latch belongs to the next key, not a held one's repeats; turning sticky off lets go what is latched or locked but not what a finger holds; slow keys accept a held key and drop a brushed one with its up; a new key replaces the waiting one; repeat starts after acceptance (through the real `Keyboard`); ups never seen down and keys down when turned on; slow and sticky together; five Shift presses on and off (every Shift down passed on has its up); presses with a key between, too slow, or Shift held while typing are not the shortcut; the right Shift's 8 s on and off, once per hold, not with a key between, not the left Shift; the most one call makes fits `Outs`.
- Mutations: the chord marking removed - 2 tests fail; slow keys passing a down at once - 5 fail.
- Builds: `cargo check --release` of `display`, `shell`, `search` for x86_64 and aarch64-unknown-none: no errors, no warnings. Kernel: `cargo check --release` x86_64 and `aarch64-unknown-none-softfloat` 0 errors 0 warnings; kernel host tests 661 pass, abi 91 pass.
- Not booted (no QEMU in this session).

## What is still missing

- Kept across a restart or login: the display's kept session (`gui::desktop::Session`) and settingsd do not hold the two yet (the proposal above).
- The `settings` window's own rows (only the search finds them).
- With sticky keys on, Super pressed alone latches rather than opening the menu at once (Ctrl+Escape does; or Super three times). Feedback on each latch and lock (X beeps, Windows shows tray icons): none yet - a panel indicator and a spoken "Shift latched" with the reader on would be the next step.
- AccessX's other parts: bounce keys (a key's second press within N ms ignored) and mouse keys.

## The goals

Everything reachable by people who cannot chord or whose hands shake (K127), with nothing changed for anyone who does not turn it on: the same events, the same timing, no extra wake-ups (the only timer, the right Shift's 8 s, is armed only while that key is held).

## Testing note

- Ordinary boots: no matched line changes. Off is the default and passes every key unchanged; the tests type with QEMU's `shift-x` combinations (`tools/taajmachine.py`), always a key between two Shift presses, so the five-presses shortcut never fires, and they never hold the right Shift.
- By hand: `display sticky on`, then Shift, A: `A`; Shift twice, then `abc`: `ABC`; Shift again, `a`: `a`. Ctrl, C in the terminal stops a program as Ctrl+C. `display slowkeys on`: a tap types nothing, a key held a third of a second types it. Shift five times: a notification "Sticky keys on/off"; the right Shift held 8 s: "Slow keys on/off".
