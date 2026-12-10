# desktop-18: window animations, and reduce motion (K231)

*Journal entry #NNN · MaK-WSL/desktop (Track F, the night of 2026-12-10: development only). Stacked on `desktop-17`. Boot tests: for a night test.*

## What was missing

K231 (the looks) asks for "animations (opening, minimising)". Every window appeared, went and came back in one frame. Every branch, the mailbox and docs/items were searched first (`git log --remotes=origin -G animat`, `git grep` on every origin branch): only the item's own text mentions animations.

The coordinator set three rules (2026-12-10):
1. a "reduce motion" setting turns animations off, and high contrast implies it;
2. short (150 ms at most), and never delaying input: a window takes keys and clicks at once, the animation is only drawing;
3. frames are skipped rather than fallen behind, and the cost per frame is measured on the host.

## What changed

- **`gui::animation`** (host-tested, no display in it):
  - **Kinds:** `Open` fades the content in; `Minimise` draws an outline from the frame to the task bar button; `Restore` draws one from the button to the frame and fades the content in.
  - **`DURATION`** is 150 ms. The curve is ease-out cubic in fixed point (`ease_out`, 0 to `ONE` = 1024): fast at first, settling at the end.
  - **From the clock (rule 3):** `Animation::at(now)` gives what to draw at `now`, in nanoseconds, and depends on nothing else. A busy display draws the moment it is at, never a frame it missed. `Animations::drawn` counts the frames drawn and those the 10 ms tick would have drawn but couldn't (skipped), and the longest and total cost.
  - **`advance(now)`** damages each outline where it was and where it is now, and each fading window's content. An ended animation is dropped, its last outline drawn over and its content drawn at full opacity.
  - At most `ANIMATIONS_MAX` (8) at once: past it the oldest ends, its window simply shown. A second animation of a window replaces the first (minimised and at once restored).
- **The display:**
  - **Rule 2:** the desktop's state changes at once, exactly as before: `Decision::Minimise`, `Decision::Restore` and `open` call `animate` after doing what they did. Nothing in delivering keys or clicks looks at animations. The frame is drawn after the batch of input is taken, as every frame is.
  - **The frame:** while any run, the loop wakes at the next tick (10 ms) at most. Before drawing, `advance` adds the damage; compose mixes a fading window's content at its share of the window's opacity (`gfx::Surface::blend`, desktop-17), and draws the outlines over the windows, under the menu and notices. The composing shortcut is not taken for a fading window, and not where an outline lies.
  - **Measured on the machine itself:** the time from the frame's moment to the screen's flush is counted. When the last animation ends the display logs `[display] animations ended: N frames, S skipped, longest X us, mean Y us`.
  - A window that closes ends its animation, its outline drawn over.
- **Reduce motion (rule 1):** display message 24, `abi::display::REDUCE_MOTION` (TheKernel), `idl/display.idl`'s `ReduceMotion`, 1 or 0. It is taken from the shell's link and from a window's `Request::Setting`. `search` has "reduce motion on" and "reduce motion off". With it or high contrast on, no animation starts, and turning either on ends those running and draws the screen again. 24 was free on every branch of TheTaaJ and TheKernel (22 is PANE, 23 MONITORS); taken in the mailbox, entry 107.
- **Reduce motion kept across a restart and a boot** (the coordinator's next ask): it is the machine's setting `desktop.reduce-motion` (K150's settingsd, `/etc/settings`), `on` or `off`.
  - **Read untrusted** (`gui::animation::read_reduce_motion`, host-tested): `on` or `off`, with spaces or a line end round it allowed for a hand-edited file. Anything else is refused and logged escaped (`{:?}`, the file's text, not ours), and **motion stays off**: a broken value must not show animations to someone who asked for none. No setting at all means animations.
  - **Never waited for:** settingsd starts after the display (init.conf), and the display must not stall. As it starts it looks up "settings.change" in its names (startup handle 10, `grant names send` and `uses settings.change` in `display.service`), sends a Watch and then a Get, and takes both answers in its loop's wait, as any channel. The watch goes first, so a change between the two is not missed.
  - **Held off until known:** from the moment the Get is sent until settingsd answers, no animation starts. So a user who needs reduce motion sees none after a restart or a boot, even for a window opened before settingsd has read its file. With no names, or no settingsd to name, nothing can be kept, and animations are on as the display starts.
  - **Watched,** as term-13 reads its zoom but also as it changes: a change by anyone who may change settings (the shell's `setting set`, a settings window) takes effect at once, read untrusted the same way. A watched change of another setting with the same prefix (`desktop.reduce-motion-x`) is not taken for it.
  - **Written** when the user changes it (`search`'s words, or display message 24 from the shell's link): `desktop.reduce-motion=on|off` sent to settingsd, not waited for. A first read still on its way is dropped then: it says what was kept before the user's choice.
- **settingsd started again** (the coordinator's next ask, as Track C's power-setting-2 does it): a watch is settingsd's own and goes with it. The display sees it go when the watch's channel closes, and logs `settingsd went - looking again in 2 s`. After 2 s (init has to start it), and then each gap doubled while it is not back, at most 60 s, it watches again and reads the value back, since a change may have come meanwhile. Until then what it was told last stays. An answer starts the gaps over at 2 s.
- **One helper for every program that watches a setting**, not a copy in each (the coordinator's wish):
  - `taaj::settings::Retry` (`user/src/settings_retry.rs`) holds the rule: the gaps, due once, back to the first on an answer. It is a file of its own that uses nothing, so gui's `tests/settings_retry.rs` takes it as a module and tests it on the host (the user crate is built for TheTaaJ only).
  - **Not in `servicefile`:** a first version put `Retry` there, but `servicefile` is TheJat-WSL's, and in mailbox 18 they said they would make a settings helper there themselves if needed. So this branch touches no file of theirs; `Retry` is offered to them for `servicefile` later (mailbox).
  - `taaj::settings::Watched` (`user/src/settings.rs`) does the rest: Watch then Get, never waiting (`waits` gives its channels for the program's own wait), `event` turns what came into `Value`, `Changed` or `Gone`, `retry` looks again when due, `set` keeps a value without waiting.
  - The display is its first user. power (`power.rs`, Track C's, on `power-setting-2`) and term (`term.rs`, Track B's, on `term-13`) are not in this branch's base and not this lane's files. Each can move onto it after these branches merge, which would remove their own copies of the same rule. Offered to both through the coordinator.
- **Not animated:** windows put back after a display restart (K204) - they were there already - and the input method's window.

## The cost per frame (rule 3)

Measured on the host (i7-13620H under WSL2) with `~/scratch-taaj/trackF/blendbench`'s `frame` program, using this branch's `gfx` and `gui`. One frame of a fade, as the display composes it: what is under the window drawn again (a copy), then the content mixed at the frame's share. 14 rounds of the 15 frames of 150 ms. The host was loaded by three kernel64-test sweeps (load 20 to 22), so the slow ends are the host's.

| Fading window | Median (ms) | 90% (ms) | Worst (ms) |
|---|---|---|---|
| 560 x 380 (search) | 0.47 | 0.60 to 0.62 | 0.78 |
| 800 x 600 | 1.0 to 1.2 | 1.2 to 1.4 | 1.7 to 1.8 |
| 1280 x 800 | 2.5 | 3.1 to 3.3 | 4.2 to 10.8 |
| 1920 x 1080 | 5.2 to 5.5 | 7.1 to 14.2 | 16.4 to 23.6 |

A minimise's outline (an 800 x 600 frame into a button): 0.01 ms median, 0.4 to 0.6 ms worst - the area it passed drawn again, and four fills.

- Up to 1280 x 800 a frame fits a 10 ms tick with room on the host. A full-screen window's fade takes about half a tick, more when the host is busy; then frames are skipped, as rule 3 says, and the animation still ends at 150 ms.
- In TheTaaJ the frame costs more than on the host (the whole compose, the copy to the screen, a VM). The display's log line is the measure there; a night test's boot gives it.

## Bugs

1. **A fading window would have been copied solid** (found while writing, before any build).
   - **Evidence:** `compose`'s shortcut copies the top window's content when it covers the whole damaged rectangle. A fading window's own damage is exactly its content, so every frame of the fade would have taken the shortcut and shown it solid from the first frame.
   - **Cause:** desktop-17 kept the shortcut for solid windows only, but a solid window fading in is not solid while it fades.
   - **Fix:** the shortcut is not taken for a window whose animation fades, nor where an outline lies.
   - **Proof:** read in the code; the boot's screen check in the Testing note would show it.

2. **search offered only two of the four keyboard layouts** (found while adding its reduce-motion words).
   - **Evidence:** `search`'s SETTINGS had "keyboard us" and "keyboard dvorak", but `input::Layout::ALL` has four since desktop-5 (German, French).
   - **Cause:** search-1 was written from settings' older list.
   - **Fix:** "keyboard de" and "keyboard fr" added (places 2 and 3 in `Layout::ALL`, as the display's LAYOUT setting reads them).
   - **Proof:** `make user64` builds it; the places checked against `Layout::ALL` by eye.

## Limits

- **The window doesn't grow or move** as it opens: only its content fades. Drawing it scaled would need a scaled copy at any size (`gfx` scales by whole numbers only), and each frame would cost more.
- **Closing isn't animated:** the window's pixels go with its program.
- **The settings window** (`settings.rs`) is another lane's, so the switch is in `search` (and the shell's `setting set desktop.reduce-motion on`).
- **A frame drawn outside the loop** (a monitor change, the magnifier) uses the last frame's moment: a fading window may show one frame late.

## Testing note

- **Host:**
  - `cd gui && cargo test`: 181 + 4 passed, with `gui::animation`'s 7:
    - a kept reduce motion read whatever the file holds: `on`, `off`, a hand-edited line; 16 bad values refused (empty, case, `yes`, `1`, an escape sequence, a NUL, a byte-order mark, non-ASCII...); every value written reads back; a watched change taken only for exactly this name; the name valid for settingsd;
    - the curve: 0 to ONE, never going back;
    - an outline from the frame to the button, its bands inside it;
    - what is drawn depends only on the time (a frame 120 ms in is 120 ms's, whatever came before);
    - a frame draws over the last outline, and an ending shows the window;
    - skipped frames counted;
    - a second animation replaces the first, and never more than 8.
  - `cd protocols && cargo test`: 41 passed. `cd kernel/abi && cargo test`: 62 passed.
  - `cd gui && cargo test --test settings_retry`: 1 passed, `a_lost_settingsd_is_looked_for_again_doubling_from_2_s_to_60` (gaps 2, 4, 8, 16, 32, 60, 60, 60 s; due once each; back to 2 s after an answer; no wrap at the end of time).
  - `display.service` parsed by `servicefile::service` (a scratch program): `names` is its 11th grant, startup handle 10, as the display reads it; `uses settings.change`.
  - `make idl` and `make idl-check`, `make user64`, `make unsafe-check` (x86_64 and AArch64 programs): passed.
  - `tools/lanes-check.py` passed; `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For a night test:** gui-test's minimise step could require `[display] animations ended: ... frames` after it, and then, after "reduce motion on" through `search`, that a minimise logs none. After `setting set desktop.reduce-motion on` and a display crash (K204), the display should log `asked settingsd`, then `reduce motion on`, and a minimise no animation. Then `service restart settingsd` (or killing it) should log `settingsd went - looking again in 2 s` and, 2 s later, `asked again`; a `setting set desktop.reduce-motion off` after that must still reach the display. A screendump 50 ms after opening a window over the wallpaper would show its content part mixed. Not added tonight (development only).
