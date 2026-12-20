# The Sound page keeps the volume without waiting (settings-sound-2)

*Journal entry #1081 · MaK-WSL/sched (the devices lane's K237), 2026-12-18. On `settings-sound-1` (807a5fc46), after its review.*

## Why

A review of `settings-sound-1` noted: "each click waits up to 5 s for settingsd inside `keep_volume` (as `volume` does). In a window, a slow settingsd freezes the page for that long; later it could be sent and the answer taken in the event loop."

`keep_volume` sends `audio.volume` to settingsd and waits up to 5 s for the answer. That is right for the `volume` command: it ends right after, and a change made just before switching off must be on the disk. In a window it is wrong. While the page waits, it draws nothing and takes no keys or clicks. Ten quick clicks on "+10" with a stuck settingsd would freeze it for up to 50 s.

## What changed

**`user/src/audio.rs`:** `keep_volume` is split in two, so a program can send without waiting.
- `send_keep_volume(level, muted)` sends the write and returns the channel the answer comes on. It returns None if there is no settings service or the write could not be sent. It closes the settings service's handle at once: the answer comes on the new channel, so closing takes nothing back.
- `kept_answer(answer)` reads the answer without waiting: Some(true) kept, Some(false) refused (or settingsd gone), None not yet.
- `keep_volume` is now `send_keep_volume`, then the same 5 s wait (`KEEP_PATIENCE`, 500 ticks), then the close. `volume` calls it as before. It sends the same message and gives the same results. The only change is that the settings handle is closed before the wait, not after it, which nothing can see.

**`user/src/latest_write.rs` (new): `LatestWrite<T>`**, one write out at a time and only the latest value. It is a small state machine with no system calls, so the host tests it from `gui/tests/latest_write.rs`, as `settings_retry` is tested.
- `want(value, now)`: with nothing out, the value is to be sent now, and is given up on at `now + patience`. With a write out, the value is held, and a newer one replaces it.
- `ended(kept, now)`: the write out ended (answered, refused, not sent, or given up on). The held value, if any, is then sent. If it is the same as the value just kept, it is dropped, since there is nothing to change.
- So twenty quick clicks make at most one write out and one held. The last click's value is always the last one sent: it is held until the write before it ends, however that ends, and is never dropped unless it was just kept.

**`user/src/bin/settings.rs`:**
- A Sound page click still tells the mixer at once, so the change is heard. Its kept write goes through `Keeping`, which holds a `LatestWrite<(u8, bool)>` and the answer's channel. The status line shows "Volume: 70%" at once.
- **The event loop** waits on the window and the answer's channel together (`next_or_answer`: `object_wait_until` on both, until the write's due tick). With no write out, it waits on the window alone, as before. Events the toolkit has already read come first (`App::next_until(0)`).
- At the top of each turn of the loop, `Keeping::settle` looks at the write out. If its answer has come or its 5 s are up, the write is ended and the held value is sent.
- **A failure** of the last value's write is shown in the status line and said to the screen reader: "Volume: 70% (not kept for the next start: settingsd refused it)", "...: no answer from settingsd in 5 s", or "...: no settings service". It goes to whichever page is shown: the Sound page's status line, or the settings' own after "Back" (About has none). A success is only logged (`[settings] kept: ...`). The end of an older write is not shown while a newer one is out.
- **At the window's end** (Close, Escape, or the window server gone), the window is closed first. Then, if a value is held, the write out is waited for (until its due tick), and the held value is kept with `keep_volume`, waited for as `volume` does. So the final value is not lost, and nobody sees the wait. A write already out with nothing held behind it is not waited for: it is with settingsd already.

## Bugs

None found. This is the review's design point, not a fault that was seen.

## Tests

- **Host:** `cd gui && cargo test --test latest_write`: 5 passed.
  - A write is sent at once and given up on after its patience.
  - Twenty quick clicks send the first value, then only the last.
  - The last value is sent after a refusal, and after a write is given up on.
  - A held value equal to one just kept is not sent again, but one not kept is.
  - An end with nothing out changes nothing.
- **clippy:** `cd user && RUSTC_BOOTSTRAP=1 cargo clippy --release --bin settings --bin volume` (x86_64, `x86_64-unknown-none-hardfloat`), compared with the same command on the base 807a5fc46. The same 44 lines of warnings; only two line numbers moved (`lib.rs`, and `settings.rs`' `ROWS`). Nothing in the new code is flagged. One `question_mark` lint in `latest_write.rs` was fixed before the comparison.
- **AArch64:** `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --target aarch64-unknown-none --bin settings --bin volume`: clean.
- No boots (the brief). The loop's wait and the exit path are checked by reading only.

## What is still missing

- **The mixer is still waited for in the loop.** `Audio::set_volume` waits for the audio service (up to `PATIENCE`, 10 s). The review was about settingsd. The mixer is the device itself, it answers at once, and the change must be heard before the page says so.
- **A window message that makes no event can delay the answer.** `App::next` waits until a message makes an event. If the window's channel is ready with one that makes none (the screen reader turned on, a resize), the loop waits there until the next event. The page is not frozen, since nothing is being asked of it, but a failure shows only at the next event. A toolkit wait on an extra handle (`App::next_or`) would fix it. That is the desktop lane's file, so it is not changed here.
- **No boot shows the page yet:** see `NNN-settings-sound-1`'s testing note.

## The goals

A window never freezes waiting for a service it only reports to. Each click is heard at once and kept in the background. Only the user's last word is written, and it is never lost.

## Testing note

Night tests, after this branch is merged:

- `kernel64-test` (its `cd gui && cargo test`) runs `tests/latest_write.rs`: 5 tests.
- `volume` boots (`sound64-test` and the others that type `volume 50` or `volume mute`): the same output as before.
- By hand (part A's list), in the desktop with a sound card:
  1. Open settings, press "Volume and mute", then press +10 quickly ten times. The page follows each click.
  2. The log has `[settings] kept: Volume: ...` for the last value.
  3. `volume` in a terminal, and after a restart, shows the last value.
  4. With settingsd stopped, a click shows "(not kept for the next start: ...)" in the status line, and the page keeps taking clicks.
