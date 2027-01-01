# look-2: the start menu's opening frame within 2 ms; cursor and icon themes

*Journal entry · MaK-WSL, 2027-01-01 (the user's theming and animations lane, after look-1). On `look-2` (from look-1's tip 6b6d3d908; TheKernel `look-2` from 3718bbe0). The design: `docs/design/look.md` §4 (the kept glass) and §6 (cursor and icon themes). Part 1, the menu's frame: `gfx/src/lib.rs` (`Image::same`), `gui/src/blur.rs` (`Glass`, `Frosted`), `gui/src/animation.rs` (`drawn` tells the longest, `what`, `is_fading`), `user/src/bin/display.rs` (the menu's looks made ahead and kept, the deferred glass, the cover, `FIXED`, the frame's parts logged, the menu bench); TheKernel: `kernel64/scripts/compose-bench.sh` (the menu's lines checked).*

## Why

look-1 left one animation over its 2 ms frame budget: the start menu's first frame of its fade took 2.4-4.3 ms (look-1's Bugs), every opening. The user's rule for the lane is that everything is fast - faster than the other systems, taking the best of what they do. A frame over budget is a frame late, seen as a stutter exactly when the user asks for something.

## What changed

**Where the time went** (measured first: look-2's instrumentation, below, in a `gui64-test` with nothing else changed): of the menu's first frame, 1.9-4.2 ms was the menu itself, of which 1.1-1.5 ms its blur (four halvings and four doublings of the 300x434 area under it) and the rest the rows: the 11 icons rasterised for the first time since the boot or the last theme change, the text laid out, and the fade's copy of what lies under it. Composing the windows under it and the copy to the screen were a tenth.

**The glass kept** (`gui::blur::Glass`): the menu's frosted glass - the blur with its tint over it - is kept with the pixels it was made of, and used again only over exactly those (`gfx::Image::same`, a compare of memory: ~40 us for the menu, against a blur's ~1000). It never needs telling what changed: anything that drew under the menu (a window, a notice, the clock) makes the compare fail. As macOS's and Windows' compositors keep their blur between frames, not per frame.

**Made ahead** (`Server::prepare_menu`, `menu_looks`): half a second after the last drawing under the closed menu, if nothing is drawn or moves then, the display makes the glass of what the back buffer shows there and warms the menu's icons - ~1 ms of idle time, once per change under it, never while animating, locked, full screen or blanked. And on the press that opens the menu, before its fade starts: the glass if it does not fit, the fade's buffers, the room a deferred frame needs. So the first frame lays kept glass and copies kept icons.

**Deferred in animations** (`Glass::frost`'s `defer`, `settle`): while the menu fades in, a window opening or closing under it (its own animation) changes what the glass is of at every frame. In an animation's frame glass kept for the same place and tint is then laid stale, what is under it now saved, and the glass made of it after the frame is on the screen (`settle_menu_glass`, which draws the menu again): the change under the menu shows one frame (10 ms) later, and no frame blurs. This is what Windows' DWM and KWin do with the last frame's blur.

**Asked on the press, kept while open**: the blur's buffers and the fade's (`FadeKept`) were asked within the first frame (look-1) - some 5 MiB with the blur's, mapped and faulted in there. Now they are asked on the press, before the fade starts (the blur's when the glass is made then, or in `settle` after a deferred frame, never within a frame); the blur's are kept while the menu is open or fading, the fade's while it fades (as look-1: the closing fade asks them in its first frame, as does a notification's, a few KiB); only the glass (~0.9 MiB for a 300x402 menu) is kept while the menu is closed. All go on the memory-pressure signal (`let_looks_go`, "the menu's looks (N KiB) given back"), the display's wait list then also waiting on pressure (`pressure_wait`). Solid menus (transparency off, high contrast) keep no glass, and a window the GPU draws lets it go at the next change under the menu or its closing; with animations off no fade buffers are asked, and none for a menu with no rows. (A first version kept all of them across openings: the hibernation test failed, below.)

**A fade's copy redone only when needed** (`fading`): a later frame copied what it drew if its key (the search, the chosen row, the colours) was the same - now also only if what lies under it is what it was (`same_under`), so the kept glass can change under it (look-1 copied a stale menu had anything changed).

**The cover** (`compose_with`): the largest opaque, non-fading window whose content covers part of a damaged area hides what is under it: the backdrop is drawn only outside it, and desk icons and windows below it that it wholly covers are not drawn. Resizes (the morph) and drags of a big window over others drew all of them first.

**The frame's parts logged**: `[display] animations ended: N frames, S skipped, longest X us, mean Y us; the longest (WHAT) used C us of the display's CPU; composed R rectangles, P pixels, in T us (to the screen .. us, the menu .. us, its blur .. us); the screen's flush .. us` - WHAT names what ran (`gui::animation::what`: "menu fade, open, 1 ghost"). Every animation's longest frame can be read off a boot.

**The bench** (`display bench compose`, `animation_bench`): the menu opened 40 times, every other time with the terminal moved a pixel under it first; each frame timed as the main loop draws it on the CPU. New lines: the menu's opening frame with nothing changed under it, with something changed, its later frames, its press, and the opening frames' parts. `compose-bench.sh` checks them.

## Not done

- **Part 2, cursor and icon themes** (look.md §6, designed and reviewed): the next commit on this branch.
- **The resize's morph** stays near the budget: its longest frame is the program's new content, drawn whole at the new size and copied to the screen (745k pixels at 1024x768): 3.3 ms before, 2.1-2.5 ms after the cover, 0.9 ms in another run. It is the content's cost, not the animation's; a GPU plan (virgl's) copies it in the GPU. Left.
- **A ghost's frame** (a closed window fading) was 2.4-2.7 ms in some runs, of which 2.1-2.3 ms "to the screen": the copy to the VGA framebuffer right after the test's QEMU screendump, when KVM's dirty logging has write-protected its pages (the same copy takes 0.1 ms a second later). A test artefact, not the display; left.
- **What lies under the menu is composed in every frame of its fade** (the windows there, ~1.3 ms of a 1.9 ms frame in one gui64 run on a busy host): the fade needs it, and a window may draw there. Keeping the windows' composed pixels while nothing under them changed (as the glass is kept) would leave the frame the menu's and the mix; left for a later step.
- **The press** still pays for the glass when what is under the menu changed within half a second before it (no idle time to make it ahead): that time is before the fade's first frame, counted as the press's (the bench's "press" line), not in the frame's budget.

## Bugs

- **`FIXED`, the display's count of its fixed waits, was 31; they are 37** (found by look-2's design review, checked by counting each `wait_on` of the main loop): the registration's wait was never counted, and look-1's transparency and shape watches came without it. With every window, choice, session and program open the wait list would have overrun its array - a panic ending the display. Now counted wait by wait in its comment: 7 + 2 x 13 + 4. Proof: the count against the loop, by two readers (me and the code review).
- **look-1's `the_theme_signal_comes_once_per_real_change` failed** (gui's host tests, at look-1's tip, every run): left 4, right 3. look-1 added the accent's theme signal and left the count at 3. Fixed to 4 with a comment; gui's 560 tests pass.
- **A fade copied a stale menu** (found writing the kept glass): `fading` reused what it drew if the key was the same, whatever changed under the menu. Now also if what is under it is the same (`same_under`).

- **The hibernation test's snapshot found no memory** (`hibernate64-uefi-test`, twice in two runs, after gui64, aarch64-gui, monitors64 and virgl64 had passed): "hibernate: the kernel made no snapshot (OutOfMemory)", then "hibernate image did not write an image". The machine has 256 MiB; the display then held the menu's glass made ahead, the blur's buffers and the fades' - "[display] memory runs low: the menu's looks (3885 KiB) given back" came in the same log, after the snapshot had failed. look-1 held none of it while idle. Now only the glass is kept while the menu is closed (~0.9 MiB); the blur's and the fades' buffers are asked on the press and given back when the menu is closed and still (`fades_ended`, `Glass::let_pending_go`), and made ahead the blur's buffers are given back at once. Proof: `hibernate64-uefi-test` passed 3 times of 3 (the display there then gave back 1017 KiB on the pressure signal, not 3885), and 3 of 3 again with the review's fixes below. A review of the fix found the notification's fade buffers sized on the press for nothing (now not) and a deferred frame's buffer asked within the frame (now on the press).

Found by the code review (an independent reader of the diff), before the final boots:
- **A busy loop**: if the made-ahead time came while something was drawn or animating, `prepare_menu` kept it due, and the loop's wait ended at once until the animation ended - frames back to back. The due time is now never in the past (`at.max(ticks() + 1)`).
- **Stale glass could stay on screen**: if `settle` could not make the glass (no memory) nothing drew the menu again, and the fade kept copying the frame with the stale glass. `settle` now returns the place whenever something waited, drops the stale glass, and the menu is drawn again (made then, or frosted or filled as without).
- **The bench timed less than it said**: the press that opens the menu makes the glass before the first frame; its time is now its own line ("the menu's press, before its first frame"). And the bench's frame is the CPU's, without a GPU plan (said in its comment).
- **Memory held**: the glass while the menu is solid, and the fade's buffers with animations off, are now let go. **The menu's looks made for a menu with no rows** (none to open): not now. **The bench's steps** waited three times 90 s as before: a fourth wait added for the menu's openings.

## Tests

- **Host:** `gfx` 39 tests, `gui` 560, all pass. New: `same_compares_a_part_with_a_whole_image`; `kept_glass_is_the_same_glass_and_only_over_what_it_was_made_of` (made and kept give `frost`'s pixels; a changed pixel, tint, opacity or place makes it again; made ahead from an image; past the surface's edge; rgb565 not kept); `a_deferred_frame_lays_the_kept_glass_and_the_new_is_made_after` (stale laid, `settle` once, then the glass of the change, as `frost` makes it; another tint not deferred); `frames_not_drawn_in_time_are_counted_skipped` extended (`drawn`'s longest, `what`, `is_fading`).
- **Coverage:** `gfx` 100.0% (floor 100), `gui` 95.7% (floor 95).
- **Bench** (`compose-bench.sh` with `COMPOSE_BOOTS=vga-1920 COMPOSE_WINDOWS=10`, KVM, 1920x1080, the menu 300x434; both the test and the build lock held, so no other build or boot ran; load 1.5-3.2 (`uptime`, other sessions' idle VMs); base = this tree with every fix gated off, built as one ISO, new = this tree; alternated base 1, new 1, base 2, new 2). Microseconds, median / p99 (least):

  | | base 1 | base 2 | new 1 | new 2 |
  |---|---|---|---|---|
  | the menu's opening frame, nothing changed under it | 2353 / 4859 (1513) | 2052 / 3948 (1449) | 878 / 1571 (411) | 728 / 1887 (330) |
  | its opening frame, something changed under it | 2031 / 3265 (1494) | 1767 / 2330 (1517) | 568 / 880 (424) | 533 / 1042 (381) |
  | its later frames | 735 / 3481 | 745 / 3555 | 605 / 1791 | 584 / 1942 |
  | opening frames: the menu drawn | 1727 / 3807 | 1500 / 3563 | 348 / 727 | 287 / 880 |
  | opening frames: its blur | 1021 / 2317 | 931 / 1716 | 79 / 234 | 67 / 201 |
  | solid, the whole screen | 1605 / 2268 | 1544 / 2143 | 1440 / 1895 | 1486 / 2157 |
  | translucent, the whole screen | 1723 / 2346 | 1722 / 2178 | 1774 / 2783 | 1777 / 2289 |
  | the terminal dragged, solid | 378 | 389 | 365 | 345 |

  The opening frame: 2.0-2.4 ms median and 3.3-4.9 ms at p99 before; 0.5-0.9 ms median and at most 1.9 ms at p99 after - under 2 ms in every one of the 80 openings. The whole screen's composition is unchanged (the cover saves a little solid; translucent has no opaque cover). The rounds ran before the code review's fixes, which change no frame's work (the press's own line was added then). A third run of the final code (new 3, load 3.9): opening frame 577 / 1295 us nothing changed, 676 / 1202 us changed, later frames 565 / 1156 us, the press 412 / 1082 us (least 63: the glass made ahead), the compose-bench script passing with its new checks.

  **The final code** (the hibernation fix and its review's, below), alternated the same way, load 1.0-2.0 but the host about twice as slow as in the first rounds (the whole screen, solid, 2.6-3.5 ms median where it was 1.5):

  | | base 1 | base 2 | new 1 | new 2 |
  |---|---|---|---|---|
  | the menu's opening frame, nothing changed under it | 4854 / 7198 (4078) | 4491 / 8117 (3921) | 1281 / 2289 (739) | 1143 / 1759 (764) |
  | its opening frame, something changed under it | 4257 / 5897 | 4596 / 5475 | 1175 / 2101 | 1221 / 1637 |
  | its later frames | 1366 / 3799 | 1363 / 3806 | 1195 / 2544 | 949 / 2379 |
  | opening frames: the menu drawn | 3685 / 6368 | 3663 / 7556 | 565 / 1388 | 547 / 886 |
  | opening frames: its blur | 2252 / 4004 | 2198 / 3134 | 134 / 535 | 130 / 309 |
  | the press, before its first frame | - | - | 1710 / 4030 (777) | 1649 / 5573 (746) |
  | solid, the whole screen | 3187 / 5843 | 3482 / 8800 | 3002 / 5126 | 2603 / 4256 |

  The opening frame 3.7-4.3 times faster at the median; at p99 (each line has 20 frames, so p99 is the slowest) two of the 80 over 2 ms, on a host where the later frames - the same work before and after - reached 3.8 ms. The base's bench has no press line (it was added with look-2). The press is now 1.6-1.7 ms median: the fade's buffers asked on it (the hibernation fix), not in a frame.
- **Boots** (KVM unless said): `gui64-test` passed (twice: after the kept glass, and with the deferred glass). Its animations' longest frames, from the log: **menu fade 1.04-1.89 ms in all 7 openings** (before: 2.4-4.6 ms; with windows opening under it 1.24-1.32 ms, its blur 0.15-0.40 ms - the settled glass after a frame), open 0.2-1.15 ms, notice fade 0.17-0.84 ms, minimise 0.12 ms, restore 0.99 ms; over: one morph 2.1 ms, one ghost 2.67 ms (to the screen 2.29 ms, the screendump's artefact), one "notice fade, open" 2.04 ms (the counter covering the screen: a full-screen copy). A third run, of the final code (load ~1): menu fade 1.50-2.14 ms over 7 openings (2.08 and 2.14 ms in two - composing the windows under the menu, 1.3 ms of the 1.9, not the menu: 0.39 and 0.59 ms), "menu fade, open" 2.00 ms; morph 2.9-3.2 ms, the first "open" 3.2 ms and a ghost 6.2 ms, all whole-screen copies or the screendump's artefact (above, Not done).
- **The final code's boots:** `gui64-test`, `aarch64-gui-test` (emulated), `monitors64-test`, `virgl64-test` and `hibernate64-uefi-test` three times, all passed (the second hibernation run was cut by the host's restart - WSL's out-of-memory kill, another session's - and run again). Earlier, on the code before the hibernation fix, `aarch64-gui-test`, `monitors64-test` and `virgl64-test` passed too.
- **Tools:** `tools/journal-check.py` and `tools/marker-check.py` pass.

## Testing note

By hand: open the start menu (the TheTaaJ button, or Super) again and again, over windows and over the wallpaper - it fades in smoothly from the first frame, frosted as before. Open a program from the terminal and at once the menu: the menu's glass follows what opens under it a frame later. In a boot's log, `grep "animations ended"` shows each animation's longest frame and what it spent it on. `display bench compose` in the terminal prints the menu's lines ("the frosted menu's opening frame ..."). `display transparency off` makes the menu solid, and the glass is let go.
