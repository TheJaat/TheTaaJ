# The volume keys (volume-keys-1)

*Journal entry #949 · MaK-WSL/sched, the night of 2026-12-16. On `volume-kept-1` (journal NNN-volume-kept-1). This is K237's next step, item 1 of the night's list (the user's yes, 2026-12-16).*

## Why

volume-kept-1 put the volume in one place, settingsd's `audio.volume`, and `volumed` puts what it says on the mixer. A keyboard's Mute, Volume Down and Volume Up keys (a multimedia keyboard's, or a laptop's Fn keys, which its firmware sends as the same codes) did nothing: no part of the input path knew them.

## What is new

- **The input crate knows the three keys**, under Linux's numbers: KEY_MUTE 113, KEY_VOLUMEDOWN 114, KEY_VOLUMEUP 115.
  - A PS/2 keyboard sends them as E0 20, E0 2E and E0 30: added to `evdev::from_scancode` and `evdev::scancode`.
  - The decoder reports them as `Key::Unknown` (no bytes for a terminal), as it does the Super keys, so `kbd` sends their codes on to the display.
  - A USB keyboard sends them as the keyboard page's usages 0x7F, 0x80 and 0x81: added to `usb::KEYS` (0x68-0x7E are still no key).
- **The display treats them as the system's keys**, whatever window has the focus, as every desktop does.
  - It watches `audio.volume` (`taaj::settings::Watched`, as with the screen-off time) to know the current volume.
  - A press writes the new value: Mute toggles, Down and Up step by 5 and repeat while held, Up unmutes. `volumed` puts it on the mixer and keeps it, so the keys, `volume` and `setting set` all go through one place.
  - Presses in a row count from the value the display set last, so they add up before settingsd's change comes back.
  - Until settingsd has answered once, a press is ignored (and said). Counted from a guess of 100, the first Volume Down would have written 95 over a kept 30. A value that is not a volume counts as 100, so the keys still work.
  - The display counts from its new value only if settingsd's channel took it. Otherwise the mixer still has the old volume, and so does the display.
  - Each press is logged as `[display] volume key: N%{, muted}`, or "(no settings service: not set)".
- **`volumekept64-test`** has a third boot. From 45%, muted: Volume Up (50%, unmuted), Volume Down twice (40%), then Mute. Each step is checked in the display's log and volumed's, and `volume` then reads 40%, muted from the mixer.

## Bugs

1. **The PS/2 decoder dropped the keys** (the test's first run: no `[display] volume key` line, and `qemu-boot: never saw "the volume is 50%"`).
   - Cause: `Decoder::feed` returns nothing for an extended code it has no `Key` for, so `kbd` never sent the code that `evdev::from_scancode` now knew.
   - Fix: E0 20, E0 2E and E0 30 become `Key::Unknown`, like the Super keys (K233).
   - Proof: the input crate's new host test (`the_volume_keys_have_codes_both_ways`: a press and a release each from the decoder, and the code back) and the second boot run, which passed.

## Review

The diff was read before its tests (the user's order: review, code, review). Three changes came out of it:
- the first-press guess (above);
- the value counted only when it was sent;
- the key constants moved out of the system keys' list, which they are not part of: `system_key` does not handle them.

## Not done

- **The consumer page.** Many USB keyboards send their media keys on a second interface, as the consumer page (Mute 0xE2, Volume Up 0xE9, Down 0xEA), not the keyboard page. The USB driver reads only the boot protocol's keyboard reports, so those keys still do nothing. That needs report descriptors to be parsed (the USB lane's).
- **No on-screen level.** The panel does not show the volume when a key is pressed. That is for the settings sound page or the panel (desktop lane).
- **In a user's (not an administrator's) session** the display holds `settings.change` itself, so the keys work there too. `volume` typed by a user still cannot keep the level (volume-kept-1's Not done).
- A step of 5 is fixed. Making it a setting can wait until someone asks.

## Testing note

- Automated: `volumekept64-test` (its third boot); the input crate's 136 host tests (one new); usb64, gui64, aarch64-keys, aarch64-gui, boot64 and screenoff64 (the display's other keys and settings).
- By hand: press Volume Up on a keyboard that has it (or Fn plus the laptop's key). The serial log says `[display] volume key: N%` and `[volumed] the volume is N% (kept)`, and the sound changes.
