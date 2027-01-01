# lock-blank-1 (K244, K125): the screen locks as it goes off, if asked

*Journal entry · MaK-WSL, 2026-12-23. On brightness-1 (the M7 line, over M5). TheTaaJ: `gui/src/idle.rs` (`Off`, `read`, `changed`; `changed_minutes` replaced), `gui/src/trusted.rs` (`lock_if_chosen`, `can_lock`), `user/src/bin/display.rs` (`blank_lock`; `blank` locks first; `set_blank` keeps the lock word). TheKernel: `scripts/screenoff-test.sh` (boot 2).*

## Why

K244's last option: "with the lock (K125) if asked". A laptop left alone goes dark after its screen-off time, but whoever opens it next has the session. M7 is a laptop used for a day.

## Design

- **One setting, not two:** `desktop.screen-off` is "MINUTES" as before, or "MINUTES lock". A second watched setting would have added channels to the display's main wait; the lock belongs with the time anyway. Old values read as before, and a word other than `lock` is refused (`NotLock`), with the time left as it is.
  - `display blank N` changes only the minutes: the lock word is kept (`Off::value`).
  - Set by `setting set desktop.screen-off "5 lock"`.
- **The lock is K125's own:** `Trusted::lock_if_chosen` locks only if a passphrase was chosen (Ctrl+Alt+L, the first time). Going off never asks for one, since nobody is there to choose it. Without one it says "[display] the screen goes off unlocked: no passphrase chosen yet (Ctrl+Alt+L chooses one)".
  - What was half-typed on the system's screen is forgotten.
  - Already locked: nothing.
- **Order:** locked before the screen is blanked and powered off. Nothing is drawn while it is off; waking draws everything, so the lock's screen is what comes back. The first key only wakes it (the blanker swallows it), so it never types into the passphrase.

## Bugs

None found.

## Tests

- Host: gui `cargo test --release idle` (7, one new: `the_setting_says_the_minutes_and_whether_to_lock`; the old `changed_minutes` checks now `changed`), `trusted` (5, one new: `going_off_locks_only_with_a_passphrase_chosen` - no passphrase: nothing; chosen, half-typed on the menu: locked and forgotten; locked again: nothing; the passphrase opens it). `cargo check --release` of display, x86-64 and AArch64: no warnings.
- **To run:** `make screenoff64-test`. Its boot 2 now reads "4 lock", refuses "4 later" and keeps the lock word through `display blank 5` (`[settings] desktop.screen-off=5 lock`).

## Not done

- No boot test waits for the screen to go off and finds it locked: that takes a minute idle and the passphrase typed through Ctrl+Alt+L. The locking itself is the host-tested `lock_if_chosen`.
- The lock's passphrase is still the lock's own, not the user's (K125's "left", after K108).
- A `display` command to set the lock word without `setting`.

## The goals

Nothing changes unless asked. The lock is the trusted path's, which no program can draw or reach.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| Ctrl+Alt+L, a passphrase twice, then it again | the screen locked, then unlocked |
| `setting set desktop.screen-off "1 lock"`, then wait a minute | the screen goes off; a key brings back the lock's screen |

Automated: `make screenoff64-test`.
