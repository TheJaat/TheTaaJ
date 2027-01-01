# suspend-wait-1: how long a suspend waits for its holders is a setting - `power.suspend-wait`, 100 to 10000 ms, 2 s when not set (K18 step 5, K158)

## Why

Step 5 of the plan in s3-steps-1's journal, and suspend-3's "still missing": before S3, power tells every watcher "suspending" and waits for READY from each that sent HOLD - always `abi::power::SUSPEND_WAIT_MS`, 2 s. Two kinds of machine want something else:
- one whose holders have real work (a file service flushing a slow disk, a document saved over the network) needs longer, or the sleep comes before the data is safe;
- a laptop whose lid was closed wants to sleep at once, and 2 s of a stuck holder is 2 s of battery and heat in a bag.

The other power settings (`power.lid`, `power.button`, `power.critical`) are already in settingsd, watched with one watch of `power.`, so this is one more name under the same watch.

## What changed

- **`devices::suspend_hold`:**
  - `WAIT_SETTING` = `power.suspend-wait`, `WAIT_MIN_MS` = 100, `WAIT_MAX_MS` = 10000.
  - `wait_from_setting(line)` reads a `name=value` line the way the action settings are read. It gives None for another setting and Some(Some(ms)) for a good value. A value that is not digits only (no sign, no unit, so "2s", "-1", "+500" and "1e3" are typos), or is out of range, gives Some(None): the old value is kept and said. An empty value means the setting was taken away and gives the default, 2 s.
  - `Round::new` takes the wait in ms. Before, it read the constant.
- **power:**
  - `Settings` holds `suspend_wait`, 2 s at start. It is read with the other three at the watch and taken in `take` when it changes, with a `[power] suspend: power.suspend-wait - holders waited for N ms at most` line. A bad value gives `[power] suspend: "..." is no wait (100 to 10000 ms): kept at N ms`.
  - `suspended` and `Watchers::wait_for_holders` take that wait. The "not answered in N ms" line says the wait that was used.
  - Settings are now also watched on a machine that can suspend but has no button, lid or battery (`sleep.is_some()`). Before, such a machine never watched settingsd, so a setting for the wait would not have been seen. At start, power says the wait once on a machine that can suspend.
- **`suspend-test.sh` (mine), boot 3:** `setting set power.suspend-wait 1000` before the holder that answers after 5 s. The test now requires the change line and "not answered in 1000 ms", which proves the setting was read. The built-in 2000 would fail it. The value stays set on that disk for boot 4, which has no stuck holder.
- No ABI change: `SUSPEND_WAIT_MS` stays the default.

## Bugs

None in the existing code. Found while reviewing my own change:
- At first, power only watched settings when it had a button, a lid or a battery. A machine that can suspend with none of those, such as QEMU's default PC with S3 on (the test's boot 3), would have kept 2 s whatever was set. I added `sleep.is_some()` to that condition.

## Tests

- `devices`: 109 host tests pass, 2 of them new:
  - `the_wait_is_the_setting`: 500 ms at 100 ticks a second is a deadline 50 ticks on, and the maximum is 1000 ticks.
  - `the_setting_read_bounded`: the bounds are allowed; spaces are trimmed; an empty value gives the default; nine typos are kept as they were (99, 10001, 0, 2s, -1, +500, 1e3, x, a number too big for u32); another setting, and a longer name that starts with this one, are not this setting; the name is under power's watched prefix.
  - The three old `Round` tests now pass the default.
- Mutations, each failing a test:
  - the range filter removed;
  - the wait ignored in favour of the constant;
  - the digits-only check removed ("+500" is then taken).
- power: `cargo check` for x86_64 and aarch64-unknown-none gives no errors. `cargo clippy --release` gives the same two old `type_complexity` warnings (`start`, `acpi_start`) and none in the new lines.
- `bash -n suspend-test.sh` passes.

## What is still missing

- **A boot.** None run yet: `suspend64-test` boot 3 is the proof.
- **The IDL's text:** `protocols/src/power.rs` (TheJat-WSL's IDL) still says READY is waited for "2 s at most". It should say "`power.suspend-wait`, 2 s when not set". I have asked them to change it.
- **The test the plan named**, a holder taking 3 s with a setting of 5 s (READY in time with a longer wait), was not added. Boot 3 proves the setting is read with a shorter wait instead, without one more boot.
- The rest of s3-steps-1's plan: the display mode after S3, and the real PC.

## The goals

The user wants a system that is easy to use and debug. Each power behaviour should be one named setting, said in the log when it changes, as `power.lid` and `power.button` are, and as Linux's `/sys/power/pm_freeze_timeout` sets its freezer's wait. The microkernel goal holds: all of it is in power and settingsd, which are programs; nothing changed in the kernel.

## Testing note

`suspend64-test` boot 3: it sets `power.suspend-wait` to 1000 and requires `[power] suspend: power.suspend-wait - holders waited for 1000 ms at most` and `... not answered in 1000 ms, suspending anyway: ... powerwatch`. Boots 1, 2 and 4 are unchanged, but power says the wait once at start on a machine that can suspend. `power64-test` and `boot64-test` are unchanged.
