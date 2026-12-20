# The window toolkit waits on other handles too (app-wait-1)

*Journal entry #1082 · MaK-WSL/sched, 2026-12-18. On `settings-sound-2` (40e7faae8), its "What is still missing".*

## Why

`settings-sound-2` made the settings window's Sound page send the kept volume to settingsd and take the answer in its event loop. Its `next_or_answer` waited on the window's channel and the answer's channel together, but read the window with `App::next`. That journal's "What is still missing" said:

> A window message that makes no event can delay the answer. `App::next` waits until a message makes an event. If the window's channel is ready with one that makes none (the screen reader turned on, a resize), the loop waits there until the next event. ... A toolkit wait on an extra handle (`App::next_or`) would fix it.

The toolkit had only `next` (wait for an event, as long as it takes) and `next_until` (the same, before a tick). Neither can wait on anything but the window, so every program that also waits for an answer, a timer or a service has to write its own wait, and gets the same detail wrong.

## What changed

**`user/src/app.rs`:**
- **`App::next_or(&mut self, extra: &[Handle], until: Option<u64>) -> Next`**, new. It waits on the window and on `extra` together, until tick `until` (None: as long as it takes). It returns:
  - `Next::Event(AppEvent)`: the window's next event.
  - `Next::Ready(index)`: `extra[index]` is ready. The program takes what is on it; until then it stays ready and is said again.
  - `Next::Timeout`: `until` reached, nothing having come.
  - `Next::Failed(Error)`: the wait itself failed (an extra handle that is not the program's). The window's events are still there, for `next`.
- A window message that makes no event (the screen reader turned on, a theme the window already has, Shift's state, half of a key's escape sequence, a resize) is taken inside `next_or`, and the wait goes on to the same deadline. So it never returns with nothing, and never holds the program past `until` or past an extra handle becoming ready.
- Events already read (the keys of one message's bytes) come first, before any wait.
- **The order of the handles:** the extra handles first, the window's channel last. The kernel gives back the lowest ready index, so a window kept busy (a drag sends a report per move) cannot starve the answer a program waits for.
- **The kernel's limit:** one wait watches at most `abi::WAIT_HANDLES_MAX` (256) handles, and the window's channel takes one place. `next_or` asserts `extra.len() <= WAIT_HANDLES_MAX - 1`.
- **`next`'s body split in two**, so `next_or` shares it: `turn(event)` is what one window event is to the program (Some event, or None when it makes none), the same match as before. `next` is the same loop as before around it, and does exactly what it did. `next_until`, `open`, `read` and the rest are unchanged.

**`user/src/app_wait.rs` (new):** the arithmetic of `next_or`, with no system calls: `handles(extra, window)` (extras, then the window), `woke(ready, extra)` (what the ready index names: `Extra(i)`, `Window`, `Timeout`) and `extra_max(WAIT_HANDLES_MAX)`. It is host-tested from `gui/tests/app_wait.rs`, as `latest_write` is.

**`user/src/window.rs`:** `Window::event_once` reads one message when the channel is ready: its event, or None for a message the library cannot read. `Window::event` skips such a message and waits for the next, which inside `next_or` could wait past the deadline; `event_once` never waits for a second one.

**`user/src/bin/settings.rs`:** `next_or_answer` no longer has its own wait. With a write out, it is `app.next_or(&[answer], Some(due))`: an event is handled, and `Ready` or `Timeout` lets `Keeping::settle` look at the answer. With no write out it is `app.next()`, as before. If the wait fails (not to be: the answer's channel is the program's own), it waits on the window alone, as it did.

## Bugs

- **`App::next_or` was added without the toolkit's lock** (found 2026-12-19 by the trial merge of the night's branches, mak-1222). Evidence: `gui/tests/toolkit_api.rs`'s `the_toolkit_is_as_its_lock_says` failed on app-wait-2 alone - `App` is stable (docs/app-guide.md, "What is stable"), and `gui/toolkit.lock` still listed 2.0's methods. Cause: the step did not run gui's `toolkit_api` test. Fix (a commit on app-wait-2): `gui::toolkit::VERSION` 2.1 (a method added: minor + 1; no other branch has a 2.1), the lock written with `TOOLKIT_LOCK=write`, a 2.1 line in the guide's history. Proof: `cargo test --test toolkit_api` in gui passes (4 of 4).
- **The kept volume's answer could wait behind a window message that makes no event** (settings-sound-2's limit). Evidence: by reading. `next_or_answer` saw the window's channel ready and called `App::next_until(0)`, which calls `next`, and `next` waits until a message makes an event. Cause: the toolkit had no wait that returns on anything but an event. Fix: `App::next_or` takes such a message and goes on waiting on both channels. Proof: by reading the loop (no boots, as the brief asks); the index arithmetic is host-tested.

## Tests

- **Host:** `cd gui && cargo test --test app_wait`: 4 passed.
  - The extra handles come first and the window last.
  - A ready index names an extra handle, or the window (index 0 with no extras).
  - Nothing ready by the deadline is a timeout.
  - The window takes one of the kernel's 256 places: 255 extras fit, and the last index is the window.
- **clippy:** `cd user && RUSTC_BOOTSTRAP=1 cargo clippy --release --bin settings --bin clock --bin video --bin calc` (x86_64), compared with the same command on the base 40e7faae8. The same 26 warnings at the same places; only two line numbers moved (`app.rs`' `next_until`, `lib.rs`). Nothing in the new code is flagged.
- **AArch64:** `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --target aarch64-unknown-none --bin settings --bin clock --bin video --bin calc`: clean.
- No boots (the brief).

## What is still missing

- **settings-sound-2's limit is gone:** "A window message that makes no event can delay the answer" no longer holds. The rest of its list stands: the mixer is still waited for in the loop, and no boot shows the page yet.
- **`next_until` keeps its old behaviour**, as the brief asks: a window message that makes no event, arriving before `at`, holds it until the next event. `clock` and `video` use it. Each could move to `next_or(&[], Some(at))`, which does not have that limit; that changes what they do, so it is left for its own step.
- **No program but settings uses `next_or` yet.** Programs that wait on the window's channel themselves (`player`, `video`) could use it in later steps.

## The goals

A window's program waits in one place for everything it waits on. A message the program never sees does not hold back one it waits for, and a busy window does not starve the rest.

## Testing note

Night tests, after this branch is merged:

- `kernel64-test` (its `cd gui && cargo test`) runs `tests/app_wait.rs`: 4 tests.
- `desktop64-test` and the other desktop boots: every window program uses `App::next`, which does what it did; their checks are unchanged.
- The settings checks (the desktop boots that open `settings` and press its buttons, and `NNN-settings-sound-2`'s list by hand): the same output as before.
- By hand (part A's list), in the desktop with a sound card: open settings, press "Volume and mute", stop settingsd, press +10, then turn the screen reader on from the shell. The failure ("not kept for the next start: no answer from settingsd in 5 s") shows 5 s after the click, without another key or click.
