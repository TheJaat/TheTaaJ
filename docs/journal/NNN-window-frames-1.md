# window-frames-1: frame callbacks - the display says when a window's frame is on the screen

*Journal entry · MaK-WSL/desktop, 2026-12-25. On `mesa-3` (a1b330332). The window protocol's request Frame 18 and event Shown 22 (`idl/window.idl`, `idl/abi.lock`), `gui::frames` (new: the display's bookkeeping and a program's pacer, host-tested), the display (`user/src/bin/display.rs`), `taaj::window` (`present`, `until_frame`, `event_before_frame`, `frame_stats`, `frame_stats_reset`, `pace_by_tick`), libc's `taaj/window.h` (`taaj_window_present`, `taaj_window_until_frame`, `taaj_window_frame_stats`, `taaj_window_frame_stats_reset`, `taaj_window_pace_by_tick`, `TAAJ_WINDOW_SHOWN`), `gldemo`, Mesa's `glwindow.c` and `glspin.c`, `ports/mesa/mesa-test.sh`; TheKernel's `kernel64/scripts/gui-test.sh` (gldemo's check); docs/app-guide.md, docs/gl.md, K230's row.*

## Why

mesa-3 left a gap (its "What is next", 3): the window protocol has no frame callback. A program cannot know when its last present reached the screen. glspin guessed with the tick - a frame clock of 10 ms - and any program that draws faster than the display composes draws frames that are drawn over before they are shown. The display composes a window's damage at most once a tick (display-frame-1), so a frame presented within the same tick as the last is held and overwritten. The guess also cannot see a minimised window, which went on drawing a hundred frames a second for nobody.

Wayland's answer is `wl_surface.frame`: the client asks, with its commit, to be told when it is a good time to draw the next frame, and the compositor answers after the frame that includes the commit is shown; presentation feedback (`wp_presentation`) adds when it was shown, the refresh interval, and whether it was discarded. This step builds the same into TheTaaJ's window protocol.

## Design

### The protocol (idl/window.idl)

```
request Frame 18        serial: u32
reply   Shown           kind: u8 (22), serial: u32, shown: u8, time: u64, refresh: u32
```

- **Frame**: "tell me when what this window has damaged so far is on the screen". The program sends it after the frame's damage, on the same channel, so the display has the damage when it reads the request. One request waits a window. A second before the first is answered answers the first at once as *discarded*: the window's pixels were drawn over before they were shown (Wayland's presentation `discarded`).
- **Shown**: the answer, once per request. `shown` is 1 drawn and flushed; 0 *throttled*: not drawn, the window minimised or the screen off; 2 *discarded*. `time` is the monotonic clock's nanoseconds (`CLOCK_MONOTONIC` in C) just after the flush. `refresh` is the display's frame interval, its tick: 10,000,000 ns. The firmware's framebuffer has no vertical blank to report. A virtio GPU's flush is fenced to the host's pace, but the display still composes by its tick.
- **Compatibility.** Two new lines in `idl/abi.lock` (`window 1 Frame 18 serial:u32`, `window 1 Shown reply ...`), written by `idl generate`, as K154 asks for something added to a version. No released layout changed, and `make idl-check` passes. Old programs never send Frame and are never sent Shown. A new program on a display that does not know Frame (it decodes nothing and ignores it) gets no answer. Its pacer stays on the tick clock until the display has answered once, so it keeps mesa-3's pacing.
- **C's layout kept.** `struct taaj_window_event`'s union gains `u.shown` with the time in two 32-bit halves (`TAAJ_WINDOW_SHOWN_NS(e)` joins them), so the union keeps its 4-byte alignment and the event stays 40 bytes. libc asserts both at every build.

### The display's bookkeeping (gui/src/frames.rs, display.rs)

The rules live in `gui::frames` so that the host tests them: `ask`, `answer`, `due`. The display keeps one `Option<Asked>` (serial, tick asked) per client.

- **Answered by the composition that draws it.** After each batch, a request from a window that is seen is answered *Shown* if the batch drew the screen. Every damage waiting goes into a composition together: display-frame-1 holds damage for a tick only all at once. So the window's own damage was in that composition.
- **Held damage holds the answer.** When display-frame-1 holds the batch's damage for the next tick, the answer waits for that tick's composition. A frame presented just after the screen was drawn is answered at the next tick: the program then draws its next frame, and no frame is presented twice in one tick.
- **Nothing to draw: the next tick, not at once.** A request with no damage waiting anywhere (a program asking without drawing) is answered at the next tick. Answering at once would let a program loop asking.
- **Not seen: once a second, throttled.** A minimised window (`Window::hidden`, which also covers one on another virtual desktop), or any window while the screen is off (K244's blanker), is answered *Throttled* a second (`HIDDEN_TICKS`, 100 ticks) after it asked. **Why throttled and not never:** a program that waits for its answer before it does anything else would stand still while minimised. Mesa's EGL on Wayland with swap interval 1 does that in `eglSwapBuffers`, which is how it hangs a client on compositors that never answer hidden surfaces. Such a program would be found hung, its audio or network work stalled with it. **Why not at the full rate:** that would draw a hundred frames a second nobody sees. Once a second is what browsers give a hidden page's timers. A window restored meanwhile is answered as any seen window, at the next composition.
- **No wake without a request.** The loop's wait wakes for a waiting request only (`frames_due`): at the next tick for a seen window, a second after asking for one not seen. With none waiting, the display sleeps exactly as before. A request costs one message each way per frame, and only programs that are drawing make them.
- `display bench` now also says how many requests were answered shown, throttled and discarded.

### A program's pacing (gui::frames::Pacer, taaj::window, libc)

`Pacer` is a program's side. `presented(now)` gives the frame's serial. `answered(serial, outcome, time)` records the answer and the present-to-screen latency. `until(now)` says how long to wait for events before drawing:

- the display has answered before, and an answer is awaited: until it comes, at most `GIVE_UP_NS` (1.2 s - past the throttled answer's second) after the present. An answer lost because the program's queue was full, or a display started again (`Event::Redraw` makes the pacer forget), stalls the program once, not for ever;
- the answer came: **not at once, but late enough** that the next frame is presented `LEAD_NS` (2 ms) before the display's next composition: `time + refresh - drawing time - LEAD_NS`, never before the answer. The drawing time is measured from each present back to the moment it was to start. It rises at once to a longer frame and falls by an eighth a frame. When the answer came after that moment, the measure is over, never under, which errs toward starting early. Why: drawn as soon as the answer came, the frame is presented in the tick the screen was just drawn in, and display-frame-1 holds it for the next tick, so the time from present to screen was most of a tick (Bugs 2). Late is safe too: the first damage in a new tick is drawn at once, and the next answer sets the aim again. A frame longer than a tick starts at the answer. A throttled or discarded answer: the next at once;
- the display has never answered: mesa-3's frame clock (a tick from one frame's due time to the next; one late makes the next due at once, with no catching up);
- `tick_only`: the frame clock even though the display answers. This is the pacing before this step, kept so that the two can be measured in one boot (glspin's `t` key, `--tick`).

`taaj::window::Window` holds one in a `Cell`. `present(rect)` sends the damage and the Frame request (a request the queue refuses: `unasked`, no answer awaited). `until_frame()` says how long to wait, and `event_before_frame()` waits that long for an event, to the nanosecond (Bugs 3). Every event read passes through `receive`, which hands Shown and Redraw to the pacer whoever reads them: `event`, `event_once`, or libc. `frame_stats()` returns the counts and latency. libc exports the same to C: `taaj_window_present`, `taaj_window_until_frame` (milliseconds, rounded up), `taaj_window_frame_stats`, `taaj_window_pace_by_tick`, and the answers as `TAAJ_WINDOW_SHOWN` events for a program that counts its own.

Users:

- **glwindow.c** (Mesa): `taaj_glwindow_present` ends with `taaj_window_present`, and `taaj_glwindow_until_frame` is `taaj_window_until_frame`. Its own frame clock and `clock_gettime` are gone: one implementation, the host-tested one.
- **glspin**: its timing line now says frames presented and frames *shown* a second, how many were shown and discarded, and the present-to-screen latency (mean, longest). It says when the display answers it throttled ("not seen") and when it is shown again. `t` switches to the tick pacing and times N more frames.
- **gldemo** (Rust, `gl`): `window.present(whole)` and `event_before_frame()` in place of damage and `event_by(ticks() + 1)`. Its line says how many the display showed and the latency.
- The toolkit's `App` (applications that draw on events) needs none of it. It ignores Shown, and its stable interface (`gui/toolkit.lock`, 2.1) is unchanged.

## Measured

glspin in mesa64-test, 640x480, 200 frames a stretch (20 on AArch64). The first stretch is paced by the display's answers. The second, `t`, is paced by the tick as before this step, in the same boot, so both see the same host. Shown a second is the display's own count of frames it answered as shown, over the stretch's wall time. Present to screen is from `taaj_window_present` to the end of the flush that showed the frame: the mean, then the longest. All x86_64 boots are under KVM, on a host whose load was 3 to 26 (other sessions' boots and builds) - the spread between boots is that.

| Boot | Pacing | Drawn (us a frame) | Presented / shown a second | Shown, discarded | Present to screen: mean, longest (us) |
|---|---|---|---|---|---|
| before (mesa-3's journal) | tick | - | 99-100 / not known | not known | not known |
| v1, default CPU | answers, drawn at once | 2329 | 100 / 100 | 199, 0 | 7582, 9188 |
| | tick | | 93 / 93 | 200, 0 | 508, 101818 (Bugs 1) |
| v1 + reset, default CPU | answers, drawn at once | 3840 | 100 / 100 | 199, 0 | 6047, 7177 |
| | tick | | 91 / 91 | 200, 0 | 758, 5016 |
| v2 (draw late), default CPU, host loaded | answers | 10037 | 74 / 73 | 199, 0 | 2883, 13042 |
| | tick | 7337 | 94 / 93 | 199, 1 | 998, 4753 |
| v2, `TAAJ_CPU=host` | answers | 3268 | 100 / 100 | 199, 0 | 3116, 9294 |
| | tick | 3502 | 98 / 97 | 197, 2 | 3369, 5179 |
| v3 (+ Bugs 3), default CPU | answers | 2285 | 100 / 100 | 199, 0 | 3326, 8039 |
| | tick | 2340 | 99 / 99 | 199, 0 | 383, 761 |
| v4 (+ Bugs 4, final), default CPU | answers | 3807 | 100 / 99 | 199, 0 | 3121, 7109 |
| | tick | 4029 | 98 / 98 | 200, 0 | 2032, 5644 |
| v4, `TAAJ_CPU=host` | answers | 3479 | 100 / 99 | 199, 0 | 3221, 7224 |
| | tick | 3664 | 99 / 98 | 198, 1 | 1025, 10126 |
| v3, AArch64 (TCG) | answers | 151759 | 5 / 5 | 19, 0 | 22452, 48453 |
| | tick | 112093 | 8 / 8 | 19, 0 | not measured (Bugs 4) |
| v4, AArch64 (TCG) | answers | 52690 | 17 / 16 | 19, 0 | 5505, 12270 |
| | tick | 58776 | 16 / 16 | 19, 0 | 5941, 10851 |

What it says:

- **Every frame presented is shown, paced by the answers.** 0 discarded in every stretch, and shown a second equals presented a second, at 99-100 whenever the host let glspin draw in under a tick. Paced by the tick, 1-2 frames a stretch were drawn over in three of the seven x86 boots, and three showed only 91-93 a second.
- **Present to screen is 3.1-3.3 ms with the answers** (from 6.0-7.6 ms drawn at once). It is steady because the aim is tied to the tick. The tick pacing ranges from 0.4 ms to 3.4 ms between boots (longest up to 10 ms), depending on where its clock falls against the display's tick. When the phase is right, it is better; "What is next" has the change that would give the answers that too.
- **AArch64 under TCG** draws far slower than a tick, so both pacings draw back to back; the answers cost nothing there. The two AArch64 boots differ threefold in drawing time: the host, not the change.
- **gldemo** (gui64-test, KVM): 99-100 shown a second, `1688 us present to screen` (v4), from 82 a second and 5871 us with Bugs 3.
- **Hidden windows**: minimised, glspin is answered throttled once a second (`not seen: the display answers its frames throttled`), so it draws one frame a second instead of 100, and none is composed. Shown again at once on Alt+Tab (`seen again`), in every boot.

## Bugs

All four are in this step's own first versions, found by its boots. None is in TheTaaJ before it.

### 1. glspin's "longest" from present to screen held the minimised stretch's

- **Evidence.** The first mesa64-test (KVM, default CPU): the stretch paced by the tick said `present to screen 508 us, longest 101818 us`. A 100 ms frame in a stretch whose mean was half a millisecond.
- **Cause.** glspin took the stretch's counts as the difference of two snapshots of `taaj_window_frame_stats`. A difference works for totals, not for a maximum. The longest was the window's since it opened, and so included a frame answered when the window came back from being minimised.
- **Fix.** `taaj_window_frame_stats_reset` (`Window::frame_stats_reset`): glspin starts each timed stretch from zero, at `g` and at `t`.
- **Proof.** The second mesa64-test, the only change this: the tick stretch's `longest 5016 us` (mean 758 us).

### 2. Drawn as soon as the answer came, a frame took most of a tick to reach the screen

- **Evidence.** The first two mesa64-tests (KVM, default CPU), glspin paced by the answers: `present to screen 7582 us, longest 9188 us` and `6047 us, longest 7177 us`. Paced by the tick in the same boots: 508 us and 758 us. The rate was right, 100 shown a second against 93 and 91, but each frame was older when shown.
- **Cause.** The answer comes just after the composition that showed the last frame. The display draws on the tick, and held damage is drawn as the tick begins. A frame drawn at once (2-4 ms) is presented in the tick the screen was just drawn in, and display-frame-1 holds it for the next tick: about a tick, less the drawing, from present to screen. The tick-paced frames had, by chance of phase, landed early in fresh ticks and were drawn at once, but at 91-93 a second.
- **Fix.** The pacer aims (`gui::frames::Pacer`, Design above). The next frame starts at `time + refresh - drawing time - LEAD_NS`, so that it is presented just before the next composition. The drawing time is measured from each present. Host tests simulate the display's rule: frames of 2.3 ms end up one shown every tick, each at most `LEAD_NS` from present to screen; frames of 80 ms are drawn back to back.
- **Proof.** Four boots with the fix (Measured, below): 99-100 shown a second, 0 discarded, a mean of 3.1-3.3 ms from present to screen, against 6.0-7.6 ms before it. What is left is the aim itself: `LEAD_NS` before the tick, plus the composition and its flush. Paced by the tick, a frame can do better, 0.4 ms in one boot, when its phase puts it just after a tick: the display then draws it at once. It holds that phase only by chance, and loses frames when it does not (91-93 shown a second in three of the seven x86 boots, and 1-2 drawn over in three). The answers hold 99-100 in every boot but the loaded one. "What is next" has the step that would get both.

### 3. gldemo waited in whole ticks, so it missed the aim

- **Evidence.** gui64-test with Bugs 2's fix: `[gldemo] 120 frames, 320x240: 2495 us a frame drawn, 82 frames a second shown; ... the display: 119 shown, 5871 us present to screen`. Fewer than 100 a second, and late.
- **Cause.** gldemo waited for events with `event_by(tick)`. The new `frame_tick()` rounded the pacer's nanoseconds up to a whole tick, so it woke at the tick after the aim. That is after the composition it aimed for, or in a tick where something else had drawn. Its measured drawing time then included the overshoot, and the aim slid back to "at once" (Bugs 2's latency).
- **Fix.** `Window::event_before_frame()`: waits for an event until the frame is due, to the nanosecond (`object_wait_for_or_signal_ns`, K191's one-shot timer), as libc's `taaj_window_wait` already did for C. `frame_tick` is gone.
- **Proof.** gui64-test with the fix (KVM): `[gldemo] 120 frames, 320x240: 1293 us a frame drawn, 100 frames a second shown; ... the display: 119 shown, 1689 us present to screen`, against 82 a second and 5871 us before it. C programs were not hit: libc's `taaj_window_wait` already waits to a deadline in nanoseconds; `taaj_window_until_frame` rounds up to the millisecond, less than `LEAD_NS`.

### 4. A frame longer than a tick, paced by the tick, was never measured

- **Evidence.** aarch64-mesa-test (TCG; glspin draws a frame in 112 ms): `paced by the tick: 20 frames ... 8 shown (19 shown, 0 discarded); present to screen 0 us, longest 0 us`. Nineteen frames shown and not one timed.
- **Cause.** Paced by the tick, a frame that takes longer than a tick finds the next one due at once, so glspin presents it right after the last, before the last's answer has come in. `Pacer::presented` replaced the frame waited for. The answer then matched nothing and was counted but not timed. glspin divided the total by the frames shown, so the mean came out 0, not "unknown".
- **Fix.** The pacer keeps the frame before the one it waits for (`earlier`). Its answer is timed and does not pace. A program that reads its waiting events before each frame, as glspin and gldemo do, has at most that one answer unread. A program that draws several frames without reading any loses the timing of the older ones, not their counts: the mean stays right because it is over those timed. `Stats` counts the frames it timed (`measured`, also in C's `struct taaj_window_frame_stats`), and the mean is over those (`mean_latency_ns`). Host test `an_answer_read_after_the_next_present_is_still_measured`, and 8 mutations of the new lines, all caught.
- **Proof.** aarch64-mesa-test with the fix: `paced by the tick: 20 frames ... 16 shown (19 shown, 0 discarded); present to screen 5941 us, longest 10851 us`.

## Tests

On the host:

- `cd gui && cargo test --lib`: 322 pass, 16 of them `frames::tests` (new). These cover the display's rules: shown by the composition that draws the frame, held with held damage, the next tick when nothing is drawn, throttled a second when not seen, a replaced request discarded. They also cover the pacer: tick pacing until the first answer, the give-up, draw-late aims, unasked and forgotten requests, counts, `tick_only`, wrapping serials, and the earlier frame of Bugs 4. A simulation of display-frame-1's rule drives the pacer with 2.3 ms and 80 ms frames. `protocol` gains round trips of Shown and Frame, and broken Shown events (cut short, outcome 3, one byte too many).
- Mutations, by hand, each run against the tests and put back:
  - `gui::frames`: 16 of the bookkeeping, 11 of draw-late and 8 of Bugs 4's lines. All are caught. Four were missed at first (`.max(time_ns)`, `ready_ns` after a throttled answer, `forget`, `unasked`) and one in Bugs 4 (the earlier frame dropped at a present with nothing waited for); a test was added for each.
  - `protocol`: Shown's and Frame's lengths are caught (after adding the "one byte too many" case). The opcodes are caught by the protocols crate's cross-check against the IDL.
- `cd protocols && cargo test`: passes. The display/window cross-check has 28 request cases (26 before), and checks Shown against `window::Shown` for each outcome.
- `cd gui && cargo test --test toolkit_api`: 4 pass; `gui/toolkit.lock` unchanged.
- `make idl-check`: passes.
- `make user64 libc64 mesa64 user-aarch64 mesa-aarch64 cprogs64 cprogs-aarch64`: no warnings.

Boots, one at a time under the test lock, on MaK-WSL (KVM for x86_64), with the final code (v4):

- `mesa64-test`: passed, with the default CPU and with `TAAJ_CPU=host`. New checks: the frame-paced stretch shown and 0 discarded, glspin told it is not seen when minimised and seen again after Alt+Tab, and the stretch paced by the tick.
- `aarch64-mesa-test`: passed.
- `gui64-test`: passed, with gldemo's new check (the display answered its frame requests).
- `aarch64-gui-test`: passed.
- `aarch64-displayescape-test`: passed.
- `displayescape64-test`: passed with v3. Its 200 random messages now include Frame requests. v4 changed only the program's side (the pacer), not the display.

gui64-test said `qemu-boot: never saw "[counter] window" after the last key` in all three of its boots here, and aarch64-gui-test said the same through `qmp-type`. The message does not fail the test. The same line is in other branches' gui64-test logs on this machine from before this step (k270c's, j99's), so it is not this step's. It looks like a `next:` that is looked for after its window has already opened; left to its own item.

## Review fixes (window-frames-2)

TheJat-WSL reviewed this step (mailbox 449: "OK to stack", five nits). All five fixed on `window-frames-2`, each checked and agreed with:

- `taaj_window_until_frame(NULL)` returns -1 with EINVAL, as `taaj_window_wait` and `taaj_window_event` do. Its 0 ("draw now") would have made a render loop given no window spin.
- window.h's thread note now names `taaj_window_present`, `taaj_window_until_frame` and `taaj_window_frame_stats` (and `_reset`): each touches the same pacing state (`Cell<Pacer>`) that `taaj_window_event` counts the answers in.
- The outcomes are renamed `TAAJ_WINDOW_FRAME_THROTTLED`, `_ON_SCREEN`, `_DISCARDED`, so they don't read as event kinds. Their one user, glspin.c, is changed too; nothing else used them (`git grep`).
- `TAAJ_WINDOW_SHOWN_NS(e)`'s comment says it evaluates `e` twice.
- `present()` asks for the frame's answer only when its damage reached the display (Bugs).

### Bugs

- **`present()` asked the display about a frame whose damage it had dropped** (found in review, nit 5).
  - Evidence: `user/src/window.rs`'s `present` sent the damage, ignoring a failed send (the display's queue full), then sent `Frame(serial)`. The display answers a Frame at its next composition, so it would answer "shown" for pixels it never got, and the pacer would count it and pace by it.
  - Cause: `damage` returned nothing, so `present` could not know.
  - Fix: `Window::damage_sent` says whether the damage went. `gui::frames::Pacer::present(damaged, now, send_frame)` sends the Frame request only if it did, and otherwise leaves the frame unasked (paced by the clock, counted in no outcome), as when the Frame request itself fails.
  - Proof: host test `frames::tests::a_frame_whose_damage_was_dropped_is_not_asked_about`. With the `!damaged` guard taken out (a hand mutation) it fails at the assertion that no request went. The full queue cannot be forced in a boot.

### Tests (MaK-WSL, 2026-12-25)

- `cd gui && cargo test`: 323 passed (the new test included), and the other suites of the crate.
- `make user64 user-aarch64 libc64 mesa64`: no warnings. `make libc-test`: passed.
- Boots, one at a time under the test lock: `make mesa64-test` **passed** (glspin's first frame on the screen to the pixel; 200 frames, 90 a second presented, 199 shown, 0 discarded; present to screen 3302 us, longest 10624 us), and `make gui64-test` **passed** (gldemo: `the display: 59 shown`, `119 shown`, the answers coming with `present`).

## What is next

- Present just after the tick, not just before it. The first damage in a tick is drawn at once, so a frame that lands just after a tick reaches the screen in about the composition's own time (0.4 ms, measured with tick pacing), not `LEAD_NS` plus that (3 ms). The pacer cannot aim there today. `time` is when the flush ended, not when the tick began, and a frame aimed a refresh after it drifts later by a composition each time until it skips a tick. That is why the aim is before the tick, where display-frame-1's held damage re-anchors every frame to the tick. The fix is one field in Shown: the tick's own start (Wayland's presentation time is the vertical blank's, for the same reason).
- A real vertical blank where there is one: a GPU driver (K217) giving the scan-out's time, so that `time` is when the frame was scanned out and `refresh` the screen's own; and the display composing on it rather than on the tick.
- EGL with a TheTaaJ platform (mesa-2/3's next): its swap with interval 1 is `taaj_window_present` plus waiting for the answer, as glwindow's present now is.
- Occluded windows (covered by others, not minimised) are answered as seen. Wayland compositors throttle those too. That needs the display to know a window is wholly covered, which its composition does not compute today.

## Testing note

Needs Mesa built once per machine (`make mesa64`, `make mesa-aarch64`, as mesa-2/3). The tests this step touches:

```
make mesa64-test                 # glspin: paced by the answers, hidden, seen again, paced by the tick
make mesa64-test TAAJ_CPU=host   # the same with the host's CPU (KVM only)
make aarch64-mesa-test
make gui64-test                  # gldemo's frames answered
make aarch64-gui-test
make displayescape64-test aarch64-displayescape-test
cd gui && cargo test --lib frames
```

The numbers (frames a second, present to screen) are printed, not checked, since KVM, TCG and a loaded host differ tenfold. The checks are that frames are answered and shown, none discarded paced by the answers, and the not-seen and seen-again lines. To compare the two pacings by hand, run `glspin --tick` or press `t` in it.
