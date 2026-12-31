# gui-fast-1: a frame does only what changed

*Journal entry · TheJat-WSL, 2026-12-30 (M6, speed). On origin/main (662eef33e; TheKernel 96ce7222). TheTaaJ:
- `user/src/bin/display.rs`: the desk kept as pixels (`Backdrop::desk`, `set_wall`, `draw`, `paint`); the top window's shortcut with its grip; shadows through `Surface::shade`; `Watch` (`display bench frames`); keys timed to a program's window (`KeyTimes::window_*`).
- `gfx/src/lib.rs`: `Surface::shade`, `Surface::move_down`, an AVX2 `mix_row` beside SSE2 and NEON, `mix_simd`.
- `gui/src/cells.rs` (new): the terminal's kept cells. `gui/src/glyphs.rs`: a glyph found in one look (`places`).
- `user/src/bin/term.rs`: cells copied from `gui::cells`. `user/src/bin/edit.rs`: rows moved, not drawn, when the view scrolls; no damage when nothing changed.
- `user/src/app.rs`: `App::settled`, a first frame already in the display's theme.
- `gui/src/protocol.rs` (`BENCH_FRAMES`), `idl/display.idl` and what `make idl` makes from it, `user/src/bin/shell.rs` (`display bench frames`).
- `tools/guibench.sh` and `make guibench64-test`; `documentation/15-graphics-desktop-and-input.md`.

TheKernel: nothing.*

## Why

The desktop should feel faster than other desktops. Measured first, the display spent most of a frame on something that never changes: the generated wallpaper was worked out pixel by pixel in every composition, about 5 ns a pixel, 10 of the 14 ms a whole 1920 x 1080 frame took. A terminal's last line lies under its resize grip, so typing at the prompt composed that line from the desk up (126 us) where a copy does (3 us). Dragging a window was bound by the same desk: 350 frames a second at 1024 x 768, 3.8 ms a frame at 1920 x 1080.

## What changed

Borrowed from compositors (Weston, Mutter, the Windows DWM): only what changed is drawn, and what never changes is drawn once.
- **The desk is pixels, made once** (`Backdrop::desk`): the gradient, or the user's picture, drawn into memory of its own and copied by rows. Made again when the picture, the theme or the size changes (`set_wall`, `make_wallpaper`). High contrast stays a fill.
- **The top window's shortcut covers its grip:** the content copied and the grip drawn over it, as the full composition does, so a terminal's last line is a copy. It is taken only when the window's pixels, as they are now, cover the area (not while a resize waits for the program).
- **Shadows** mixed a row at a time (`Surface::shade`, the same bits as `mix` a pixel at a time).
- **AVX2 blends:** eight pixels at a time where CPUID and XGETBV say the CPU and the system have it, SSE2 for the rest of the row. Every way is `mix_bytes`'s bits, tested for every value.
- **The terminal keeps its cells** (`gui::cells`, 512 slots, direct mapped): a bitmap-font cell with no cursor is drawn once for its character, look and colours and copied after. **TrueType glyphs** were already kept; finding one now takes one look (`Glyphs::places`) instead of a search through up to 512, and the oldest is replaced in a ring instead of `remove(0)`.
- **The editor scrolls by moving pixels:** a fingerprint of each row (`print`), the best shift found (`scroll_rows`), the rows moved with `move_up` or `move_down` and only the rows that differ drawn. A key that changes nothing (its code before its bytes, its release) sends no damage, and the status line is drawn only when its text changes.
- **First frames in the right theme** (`App::settled`): the display tells a new window high contrast, the light theme and subpixel text right after `Opened`; `taaj::app` looks for them for about 0.3 ms (at most 1000 looks) before the program draws, so calc in high contrast is not drawn dark first.
- **Measuring:** `display bench frames` (on, then off: each batch from its damage to the screen flushed, median, p99, worst, pixels, how many over 16.7 ms, and each new window's first frame on the screen, from its opening and from the menu's start); `display keys N` also times keys to a program's window up to that window's next frame. `make guibench64-test` runs a terminal scrolling 20,000 lines, `edit` paged, typed into and scrolled through a 5,000-line file, and calc started from the menu.

Already there, and kept: damage per window and for the screen, one composition a tick for what windows drew (display-frame-1), frame requests answered once a frame (window-frames-1), the terminal scrolling by moving pixels (term-scroll-1), and a virtio GPU sent only the damaged rectangles (gpu-2).

## Before and after

KVM, the same host, the same disk, before and after images alternated (two rounds; the table is round 1, round 2 ran beside other sessions' boots at a load of 13-20 and is slower for both, by the same ratios). "Before" is this branch with the changes turned off, which is origin/main's drawing.

| What | Before | After |
|---|---|---|
| Composition of the 1024x768 screen, 1 CPU (median) | 4460 us | 558 us |
| The same, 4 CPUs | 4407 us | 488 us |
| The same, virtio GPU 1280x800 | 5742 us | 606 us |
| Dragging a window, 1 CPU | 386 frames/s | 3314 frames/s |
| Dragging a window, 4 CPUs | 385 frames/s | 3754 frames/s |
| Dragging a window, virtio GPU | 328 frames/s | 3098 frames/s |
| 1920x1080, whole screen (median) | 13434 us | 2812 us |
| 1920x1080, a terminal line | 104 us | 3 us |
| 1920x1080, the terminal's content | 3082 us | 148 us |
| 1920x1080, the terminal dragged a pixel | 3430 us | 409 us |
| 1920x1080 translucent, the terminal dragged | 3477 us | 526 us |
| 2560x1440 (2x), the terminal dragged | 4327 us | 896 us |
| Terminal: 20,000 lines with `cat` | 0.16 s | 0.15 s |
| Terminal scrolling: frames over 16.7 ms | 0 of 58 | 0 of 57 |
| Terminal scrolling: frame p99 | 3374 us | 401 us |
| `edit`: first frame after its window opened | 7862 us | 2424 us |
| `edit`: key to its frame on the screen (median of 4 x 20) | 2378-3917 us | 514-886 us |
| calc: first frame from the menu's start | 9381 us | 7461 us |
| Key to the terminal's glyph on the screen (deskbench) | 121 us | 178 us |

The key to the terminal's glyph was 117-202 us before and 130-178 us after across the runs: it is the IPC round trip and the terminal's own work, not the drawing, and stays far under the 10 ms target. Every frame is under a 60 Hz frame's 16.7 ms.

Beside Linux in the same VM: Alpine 3.25 (virt), fbcon on bochs-drm at 1024x768, the same 20,000 lines written to the console, took 0.47 to 1.29 s (three runs); TheTaaJ's terminal window, composed on the desktop, 0.15 to 0.24 s. A Weston or X desktop was not tried: Alpine's virt image ships neither, and the console is the Linux screen that image has.

## Not done

- Weston or X in the same VM, for a desktop beside a desktop (above): it needs a Linux image with them installed.
- The pointer's cost a move (11-32 us across runs, before and after alike) is the arrow drawn into the screen with VGA; it was not changed.
- calc's start from the menu is mostly starting a process (init, the loader); its first frame comes about 1-3 ms after its window opens.
- TrueType in the terminal stays later (the user's decision); its glyphs are kept already.

## Bugs

Found by the reviewer, fixed before the commit:
- The key-to-window timing ended early: a key's code, sent before its bytes, made `edit` redraw its status line and send damage. `edit` now draws the status line only when its text changes and sends no damage when nothing was drawn.
- `window_shown` dropped keys past a group of 20 when several arrived together, so guibench could miss its fourth line. Every waiting key is now counted into the next group.
- `edit`'s row fingerprint held the focus in every row, so after a focus change no shift matched. It is in the cursor's row only.
- The shortcut with the grip copied the window's pixels even when they were smaller than its content (a resize waiting for the program) or missing. It now requires them to cover the area.
- aarch64-edit-test failed 2 of 4 times: "calc did not draw in high contrast". Before, calc drew its first frame in the dark theme and then again in high contrast; the faster display showed the dark one in time for the screendump. Fixed by `App::settled` (3 of 3, and the "before" variant 3 of 3). The reviewer's round-2 note that a setting may still be on its way from the display's CPU is covered by looking for 0.3 ms, not once.

## Tests

- Host: `cd gfx && cargo test` (29, with the AVX2 and SSE2 blends against `mix_bytes` for every value, `shade` and `move_down`), `cd gui && cargo test` (cells, glyphs and the rest).
- `make idl-check`.
- Boots: gui64-test, aarch64-gui-test, edit64-test, aarch64-edit-test (three times), screen64-test, deskbench64-test, guibench64-test, and composebench (vga-1920, gpu-1920, vga-2560).

## Fix after stack-batch-2's test

MaK-WSL's stack-batch-2 found two problems in this branch: gfx at 97.8% line coverage against its floor of 100, and hibernate64-uefi-test killed for memory in 3 of 7 runs (0 of 7 before this branch). Fixed in batch2-gui-fix-1, on stack-batch-2 (TheTaaJ f2be8f14a, TheKernel d996ad39).

**Coverage.** The blend's way is chosen by the CPU, so the AVX2 host that runs the tests never took the SSE2 or one-at-a-time branches, and no test called `mix_simd`. `mix_row` now takes a `Way` (one at a time, four, or AVX2's eight). AVX2's way carries a `HasAvx2` that only `simd::avx2` makes, so it cannot be chosen on a CPU without AVX2. Under test, `simd::way` is narrowed per thread to what the test asks (`tests::narrowed`, `with_way`), never wider than the CPU has. Each way is checked bit for bit against `mix_bytes`: widths 0 to 41, starts 0 to 8, alphas 0 and 255 and in between, black and white pixels, `simd::mix_row`'s count, and every 15th channel value (every value in a release build) at every alpha. CPUID and XGETBV are read through `has_avx2`, which takes the values as arguments, and the answer is kept by `kept`; both are tested with made-up values. `has_avx2`'s test checks that leaf 7 and XCR0 are read only when allowed, and that this CPU's answer matches the standard library's. The AVX2 test passes over itself with a `skipped:` line on an x86-64 without AVX2, which coverage counts as a failure: there the AVX2 code cannot run. `shade`'s test now has alphas 0 and 255. gfx: 35 tests, coverage 100.0% (floor unchanged).

**hibernate64-uefi-test: measured.** The machine has 65268 frames, and the kernel keeps 1814 of them as its reserve. The snapshot takes the pages in use plus 1024 (`pages_for`). On stack-batch-2 it held 29736 to 29742 pages, and after it about 2,600 frames were left for programs. `hibernate` then made its key: Argon2id's 8 MiB (2048 frames), in a heap that is never swapped (`swap no`), while the file service wrote the image. The desk's pixels are 1280 x 760 x 4 bytes = 3800 KiB, 950 pages. They count twice, once in use and once in the copy, so they took about 1,900 of those frames. The failing run reproduced here (boot 4): `[hibernate] snapshot: 1 of 1 other CPUs parked`, then `"hibernate" killed: out of memory ... with 4 MiB`, killed halfway through Argon2id's memory.

**hibernate: the keys before the snapshot** (`image`). The salts, K (Argon2id, or keyd's answer), and the image's own key from K and salt2 are made first; K is wiped, and then the snapshot is taken. None of them needs anything from the snapshot. The frame count and the copies are put in the header after it. Argon2id's 8 MiB is freed, and so given back to the machine, before the copy; after the copy the program needs only its buffers (a 66 KiB batch), the mapping's page tables and the file service's messages. This is the robust part: a few MiB more in use no longer meets a fixed 8 MiB need at the moment the machine has least. Secrets: the image's key is now in the snapshot, sealed under itself, with the stack temporaries that made it. Before this change the snapshot already held what the key follows from: the passphrase for a passphrase's image, keyd's memory (its ring, or the key it keeps at a screen lock) for a keyring's. Every key is wiped on every return, including a snapshot that fails or is refused and the return after a resume (Key's Drop). A refused snapshot now costs the Argon2id time for nothing.

**display: the desk's pixels are a cache.** While it keeps them, the display waits on the kernel's memory-pressure signal (K86). When the signal is ready it gives them back (`let_desk_go`, which prints their size) and draws the desk a pixel at a time, as before this branch; the pixels on the screen are the same either way. They are made again only when the signal is not ready, and memory has not been seen low for 30 s (`DESK_REST_NS`, `note_pressure`, looked at on every wake while the pixels are gone). So a hibernation writing its image does not get them back mid-write while memory stays low, and a machine at its low line makes at most one desk-sized copy (3.8 MiB here, 7.9 at 1920x1080) each 30 s. The signal is waited on last, and only while the pixels are kept, so a level-triggered signal never spins the loop. In every boot of the runs below, the pixels (3800 KiB) were given back as `hibernate` made its key, before the copy: Argon2id's 8 MiB took free memory under the pressure level (3 x the reserve, 5442 frames) before it was freed again. Snapshots of 28746 to 29402 pages, against 29736 to 29742 before.

Bugs found by the reviewer: none in the first round. Two low notes were fixed: the AVX2 test printed `skipped:` on CPUs that are not x86 too, and `narrowed` was unused on targets without SIMD.

Tests: gfx and gui host tests; `python3 tools/coverage.py gfx` 100.0%; hibernate64-uefi-test 7 of 7 passed (and one trial run before them), two at a time beside another lane's QEMU, so two or three machines ran at once (stack-batch-2 itself: failed in boot 4 here, 1 run); gui64-test once: the display's steps pass; it fails later at stack-batch-2's known files-launch-1 opener and the shell's panic at shell.rs:6594 (clip.avi opened in edit), as in MaK-WSL's run; the desktop bench rows (`bench/run.py taaj`, 1024x768, 2 CPUs, KVM, `--no-wait` because another lane's boots kept the host busy, before and after alternated, two rounds of 3 counted runs, medians): composition 500 / 482 us before and 509 / 467 us after; dragging 3722 / 3638 frames/s before and 3689 / 3787 after (gui-fast-1's own before: 4460 us, 386 frames/s). The speed is kept.

## Testing note

`make guibench64-test` prints the terminal's scroll frames, `edit`'s first frame and keys, and calc's start. By hand: `display bench frames`, do anything, `display bench frames` again for the frame times; `display keys 20` and type 20 keys into a window for key to frame. Nothing to set.
