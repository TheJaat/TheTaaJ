# next_until without its old limit; player and video wait through the toolkit (app-wait-2)

*Journal entry #1083 · MaK-WSL/sched, 2026-12-18. On `app-wait-1` (c7456874a), its "What is still missing".*

## Why

`app-wait-1` added `App::next_or(extra, until)`, which takes a window message that makes no event and goes on waiting to the same deadline. Its "What is still missing" left two things:

> **`next_until` keeps its old behaviour**: a window message that makes no event, arriving before `at`, holds it until the next event. `clock` and `video` use it.
>
> **No program but settings uses `next_or` yet.** Programs that wait on the window's channel themselves (`player`, `video`) could use it in later steps.

The old `next_until(at)` asked the kernel whether the window's channel was ready by `at` (`Window::event_by`), and if it was, called `next`, which waits until a message makes an event. So the screen reader turned on, a theme the window already had, Shift pressed alone, or half of a key's escape sequence arriving before `at` held the program until the next key or click. For the clock, the time and the timer stopped being shown. For `video`, the film stopped between two frames.

`player` and `video` had the same detail in their own loops. While playing, each looked at the window's channel without waiting (`event_by(taaj::ticks())`) and, if it was ready, called `App::next`. A message that makes no event then held the program in `next` with the sound or the film stopped until the next key or click. Keys already read but not yet given out (one message's bytes can make several keys) waited for the next message, because `event_by` looks only at the channel, not at the keys the toolkit already holds.

## What changed

**`user/src/app.rs`: `App::next_until(at)`** is now `next_or(&[], Some(at))`, with the answers mapped to its old return type:
- `Next::Event(event)` is `Some(event)`, and `Some(AppEvent::Gone)` when the window is gone, as before.
- `Next::Timeout` is `None`, as before.
- `Next::Failed(_)` is `None`, as before: `event_by` said "not ready" when the wait failed. That would be on the window's own channel, so it is not expected to happen.
- `Next::Ready(_)` cannot come, since there are no extra handles. It is mapped to `None` so the match is complete.
- Events already read still come first, before any wait, as before. Only the limit is gone: a message that makes no event is taken and the wait goes on to the same `at`. The doc comment says so.

Its callers need no change, and none relied on the old behaviour:
- **`clock`** (`next_until(ticks() + every)`): on `None` it shows the time and waits again. It now does so on time, also while the window gets messages that make no event.
- **`video`'s `wait_until(due)`** (waiting between frames, answering the window): `None` means "due reached", as before. It is now never late because of such a message.

**`user/src/bin/player.rs`** and **`user/src/bin/video.rs`, their main loops:** while playing, the look at the window is `app.next_or(&[], Some(taaj::ticks()))`. A deadline of now waits for nothing (the same kernel call `event_by(taaj::ticks())` made). `Next::Event` is handled. `Timeout` and `Failed` go on with the next message of samples or the next chunk, as `event_by` returning false did. When not playing, each still calls `App::next`, which waits for an event because there is nothing else to wait on. The loop is now one `let event = if playing { ... } else { app.next() }` in both programs, and the `match` that follows is unchanged.

**Why no extra handles in `player` and `video`:** neither has another handle to wait on. `player` sends its samples with `card.samples(...)`, and `video` decodes chunks from a file it reads and sends sound with `card.samples(...)`. These are calls that return when the card has taken the samples (its own pacing), not channels whose readiness the program waits for. The window is the only thing either waits on, so `next_or` with no extras is the clean fit. No timer channel or decoder channel exists to add.

**Other programs that use `App` and wait on `app.window` themselves:** none besides `player` and `video`. Searched with `event_by`, `object_wait*`, `window.handle()` and `window.event(` in every `user/src/bin/*.rs` that calls `App::open`/`App::open_on`. `settings`' remaining `object_wait_until(&[answer], ...)` (at the window's end, waiting for the last kept volume) waits on the answer alone, not the window. `chooser`'s `object_wait` is the chooser service's request loop, not a window. Three programs use `Window` directly, without `App`, and wait themselves: `counter` (`event_by(at)` for its attention test), `gldemo` (`event_by(ticks() + 1)` between frames) and `term` (window, terminal and child handles in one wait). They read raw `Window` events, where every decoded message is an event, so they do not have `next`'s problem with messages that make no event. They are out of this step.

## Bugs

- **`next_until` held the program past `at` on a window message that made no event** (`app-wait-1`'s limit). Evidence: from reading the code. `event_by(at)` returned true for any message, then `next` looped until a message made an event. Cause: `next_until` was "ready?" followed by an unbounded `next`. Fix: `next_until` is `next_or(&[], Some(at))`. Proof: `next_or`'s loop takes such a message and waits again to the same `at` (`app-wait-1`'s journal; its index arithmetic is host-tested in `gui/tests/app_wait.rs`). No boots (the brief).
- **`player` and `video` stopped playing on a window message that made no event, and left keys already read waiting.** Evidence: from reading the code. `event_by(taaj::ticks())` returned true, then `App::next` waited for an event with no samples or frames sent. And `event_by` returned false with keys in the toolkit's `pending`. Cause: each program's own look at the channel was followed by an unbounded `next`, and the look did not see the keys already held. Fix: `next_or(&[], Some(taaj::ticks()))`, which gives out the keys already read first and takes messages that make no event without waiting. Proof: from reading the code (no boots).

## Tests

- **Host:** `cd gui && cargo test --test app_wait`: 4 passed (unchanged; this step adds no new logic without system calls).
- **clippy:** `cd user && RUSTC_BOOTSTRAP=1 cargo clippy --release --bin clock --bin video --bin player --bin settings` (x86_64), compared with the same command on the base c7456874a: 24 warnings before and 24 after, in the same files with the same counts per file. Nothing in the changed code is flagged.
- **AArch64:** `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --target aarch64-unknown-none --bin clock --bin video --bin player --bin settings`: clean, no warnings.
- No boots (the brief).

## What is still missing

- **`app-wait-1`'s two notes are done:** `next_until` no longer has the limit, and the two programs that waited on the window themselves (`player`, `video`) use `next_or`.
- **No boot shows the difference yet.** No test turns the screen reader on, or sends any other message that makes no event, while the clock ticks or a film or sound plays. A check could be added: in `gui64-test`, `display reader on` while `clock timer 2` runs, with the timer still done in about 2 s. In `video64-test`, the same while the film plays, with the frames still shown. That is left for a later step.
- **`counter`, `gldemo` and `term`** wait on the window themselves through `Window` (not `App`). They do not have `next`'s limit (see above), and they stay as they are.

## The goals

A window's program waits in one place, the toolkit, for everything it waits on. A message the program never sees does not stop a clock, a sound or a film.

## Testing note

Night tests, after this branch is merged:

- `kernel64-test` (its `cd gui && cargo test`): `tests/app_wait.rs`, 4 tests, unchanged.
- `gui64-test` (`scripts/gui-test.sh x86_64`): opens `clock timer 2` and checks `[clock] window N open, 300x230`, "the timer of 2 s is done", its notification, the stopwatch started and stopped with Space, and Escape closing it. This is `next_until`'s caller. The same output is expected.
- `video64-test` (`scripts/video-test.sh`): `video test-clip.avi &` plays the film to the end, with its frames and its 440 Hz sound. This covers `wait_until` (`next_until`) and the main loop's `next_or`. The same output is expected.
- `audio64-test` (`scripts/audio-test.sh`): `player tone.wav &` until "played to the end", then Alt+F4 until `[player] closed`. This covers player's main loop, playing and stopped. The same output is expected.
- `chooser-media64-test` (`scripts/chooser-media-test.sh`): `player` and `video` with no FILE, picked in the chooser, and a cancel ending `video`. The same output is expected.
- `desktop64-test` and the other desktop boots: every other window program uses `App::next`, which is unchanged. Their checks are unchanged.
