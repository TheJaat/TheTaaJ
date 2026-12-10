# The terminal says a window's own text after the display's (reader-queue-term-1)

*Journal entry #NNN · MaK-WSL/desktop (Track B of the MaK-WSL/sched session), 2026-12-11. On `reader-queue-1` (Track F's). Boot tests: for the night.*

## Why

Track F's `reader-queue-1` (mailbox 149, K127) sends a window's own text, `Request::Say`, to the terminal as a new window event, 19 `SpeakAfter`. It is said after the display's words and never over them (`taaj::speaker::say_after`). `term.rs` is mine, and its event match sent `SpeakAfter` to `_ => {}`: without this arm, windows' text goes unsaid. The coordinator asked for it on a branch stacked on reader-queue-1.

## What it is

- **`gui::spoken::Voice::of(&Event)`:** what the terminal's voice does with an event.
  - `Speak`: said at once (`Say`), or `Hush` when it is empty or not UTF-8, as before.
  - `SpeakAfter`: `After`, or nothing when it is empty or not UTF-8. A window's text never hushes the display's words.
  - Anything else: nothing.
- It is a function in `gui`, not code in `term.rs`'s loop, so that it can be host-tested.
- **`term.rs`:** one arm for both events. It starts the speaker as before, then calls `say`, `say_after` or `hush`.

## Bugs

None found.

## How I checked it

- `cargo test` in `gui/`: 182. New: `a_window_s_text_is_said_after_the_display_s_words`:
  - `Speak` with text, empty, and not UTF-8;
  - `SpeakAfter` with text, empty, and not UTF-8 (never a hush);
  - another event;
  - both events encoded and decoded through the window protocol.
- `term` built for x86_64 and AArch64, with no warnings.
- **Merge-tested with my `voice-1`** (TheTaaJ and TheKernel each merged, no commit):
  - the code merges with no conflict (`gui/src/spoken.rs`, `user/src/speaker.rs` with voice-1's `take` and Track F's `queue`, `term.rs`), and `term` builds;
  - the conflicts are only `docs/who-does-what.md` and the kernel's `gui-test.sh`, from the two branches' bases, not this change.
- Boot tests: for the night, with reader-queue-1's `speech64-test` (the display's "Window: ..." said before the window's line).

## Not done

Nothing of this item.

## For the coordinator

- **Merge together with `reader-queue-1`,** right after it: that branch alone leaves windows silent. TheKernel is reader-queue-1's, unchanged.
- With `voice-1`: merge in either order. Only the docs and gui-test.sh need a hand.

## Testing note

- `cargo test` in `gui/`: 182. New: `a_window_s_text_is_said_after_the_display_s_words` (Speak, SpeakAfter, empty and bad text; through the protocol and back).
- `term` built for x86_64 and AArch64, with no warnings.
- Merge-tested with `voice-1`: the code merges clean and `term` builds.
- Boot tests: for the night, with reader-queue-1's `speech64-test`.
