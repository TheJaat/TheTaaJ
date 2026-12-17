# K116's last part: the key repeat's timing as a setting (k116-repeat-1)

*Journal entry #NNN · MaK-WSL/desktop, the night of 2026-12-17. Item 10 of the night's list (the user's yes). TheKernel and TheTaaJ commits on branch `k116-repeat-1` of each.*

## Why

K116's row had two things left: "layouts beyond ASCII and AltGr (with K43), the repeat's timing as a setting (K150)". The search before starting found the layouts done under K234: German and French with AltGr and dead keys (desktop-5), the UK, Spain and Italy (layouts-1), and the settings window's row for them (settings-layouts-1, all in full-1218). That left the repeat. It was fixed at half a second, then 25 a second (`usb::REPEAT_DELAY`, `REPEAT_INTERVAL`). That is too fast for some people, whose held keys type twice, and too slow for others. Every desktop lets the user set it.

## What is new

- **The setting:** `keyboard.repeat`, in settingsd (K150). `DELAY,RATE` (milliseconds before the first repeat, then repeats a second) or `off`. It is one word, because `setting set NAME VALUE` takes one, and one value also means one read and one watch that cannot disagree. None kept: `500,25`, what the display always did.
- **Reading it** (`input::keyboard`, host-tested): `read_repeat` takes digits only (at most five, so no overflow), a delay of 100 to 2000 ms (`REPEAT_DELAY_MS`) and a rate of 1 to 50 (`REPEAT_RATE`). Anything else is refused, `NotTiming` or `OutOfRange`. `changed_repeat` reads a watched change only for its own name (a watch is by prefix). `RepeatTiming::ticks` turns it into the display's ticks: the delay rounded up, never sooner than asked; the interval rounded to the nearest, at least a tick. At 100 ticks a second, 50 a second is the most that can differ, hence the cap.
- **`usb::Repeat`** keeps its delay and interval as fields (`set_timing`), with `None` for no repeat: `next` and `due` then give nothing, so the display has nothing to wake for. A key held while the timing changes keeps its next planned repeat, then follows the new interval. A new key waits the new delay. `Keyboard::set_repeat` hands it on.
- **The display** reads and watches the setting like the screen-off time (`ask_repeat`, `repeat_setting_event`, `taaj::settings::Watched`, looked for again when settingsd goes). It says each value it takes (`[display] key repeat: keyboard.repeat says 100,50 - after 100 ms, then 50 a second`), the default when none is kept, and a refused value with its reason, keeping the timing it had.
- usbhid's own repeat, for the text console without a display, keeps the fixed default. It is a different path (init.rs's serial terminal) with no settings access.

## Bugs

### 1. The display's wait list was two short since the volume's watch

- **Evidence:** found in review while adding the fourth watched setting. `FIXED`, the waits before the windows', was 10, and its comment counted "two settings watched". There are 6 fixed channels (messages, keys, windows, the link, the decisions, the pings) and up to 2 for each watched setting (a read's answer and the watch's changes). volume-keys-1 (K237, mine) added the volume's watch, which made it 12, and did not change `FIXED`.
- **Effect it could have had:** the arrays are `FIXED + WINDOWS_MAX + CHOICES_MAX` long, so the extra two only ran into the windows' room. With every window slot and choice in use while two settings' reads were awaited, `wait_on` would have indexed past the arrays and the display would have panicked. Never seen: it needs a full desktop at the moment settingsd is asked again.
- **Fix:** `FIXED = 6 + 2 * SETTINGS_WATCHED`, with `SETTINGS_WATCHED = 4` naming the four (reduce motion, screen-off, volume, key repeat), so the next watch changes one number next to its list.
- **Proof:** by reading. The four `if let Some(watched)` blocks in the loop are the four counted. No test fills every window slot.

No other bug found by review or by the tests below.

## Testing note

- **Host:** `cd input && cargo test`: 141 tests, 0 failed, 5 of them new: `the_repeat_setting_reads_a_delay_and_a_rate_or_off` (refusals: empty, one number, signs, spaces, hex, exponent, a NUL, out of range on both sides, six digits), `a_watched_change_is_read_only_for_its_own_name` (and each timing written by `Display` reads back the same), `the_timing_in_ticks` (the default is exactly the old 50 and 4 ticks; rounding up and to the nearest; a slow clock), `a_set_repeat_changes_when_a_held_key_repeats`, `with_repeat_off_a_held_key_is_pressed_once`.
- `display` checks for x86_64 and AArch64, and `usbhid` for x86_64, with no warning.
- Boots (MaK-WSL, 2026-12-17, at a01ee67f6 and TheKernel 4f80b8a, KVM): `gui64-test` passed (356 s; repeat off, then 100,50, then 500,25 restored), `aarch64-gui-test` (249 s), `screenoff64-test` (65 s) and `volumekept64-test` (139 s), the two other settings the display watches.
