# btd-keys-up-1 (M5, K285): btd lets go of every key held as it starts, as the other keyboard drivers do

*Journal entry · MaK-WSL, 2026-12-24. On night-r3-1 (25616e380), which holds bt-k219-1 (Bluetooth keyboards in btd). TheTaaJ: btd. No kernel change.*

## Why

K285 (k285-1, entry 1243) made kbd, hid and usbhid send `abi::display::KEYS_UP` as they start. A driver that ended with a key down took that key's up with it. Without a message at its next start, the display would repeat the key for ever with nobody pressing it. K285's row left one driver: btd, whose Bluetooth keyboards (bt-hogp-1, bt-classic-hid-1, bt-k219-1) type through the same `taaj::keys::Out` path, to be done "when they merge". They are merged in round 3 (night-r3-1).

## What changed

btd calls `keys_up()` on its `keys::Out` once, right after making it and before any keyboard can type. A comment says why.

btd already handles the other two ways a Bluetooth keyboard can go away, so nothing else was needed (checked by reading):
- **A link lost:** `Act::LinkDown`, encryption lost (`Do::Security` with `Security::None`) and the other closes all go through `Keyboards::end`, which says each held key up (`keyboard.let_go`).
- **The radio lost:** the end of `drive()` calls `Keyboards::end` for every keyboard.

So only btd's own end (a crash, init's watchdog, `service restart btd`) lost the ups, and that is what this covers.

## Bugs

None found.

## Tests

- btd builds for x86-64. The check ran under a 1.5-CPU cap while round 3's full test was running.
- **Not booted with a key held across the restart.** bt-sim64-test restarts btd (`service restart btd`) but its simulated keyboard holds no key then. The display prints `[display] a keyboard's driver started: N keys held let go` only when N > 0, so that step shows only that btd still starts. A boot test holding a key across a driver's restart is still open in K285's row, for kbd (QMP's down-only event) and now for btd (the simulated keyboard would need a "hold" step).
- The full test of the round this goes into runs bt-sim64, whose restart step must still pass.

## Not done

- **KEY carrying its driver** (K285's row): KEYS_UP lets go of the keys every driver said are down. So a btd restart lets go of a PS/2 key held at that moment too, as a kbd restart already lets go of a Bluetooth key. That is harmless: the key's next press is a press. Still open in the row.

## The goals

No key repeats for ever after any keyboard driver, wired or wireless, starts again.

## Testing note

Boot steps for MaK (x86_64): `make bt-sim64-test`. In its log, after `service restart btd`, `[btd] bonds loaded from` is still seen, and the keyboard types as before.
