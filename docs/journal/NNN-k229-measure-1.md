# What composing the screen costs at 1024x768, 1920x1080 and 2560x1440 (k229-measure-1, K229's step 2)

*Journal entry #NNN · MaK-WSL/desktop, 2026-12-19. On `mak-1222` (7017f0010). K229 (the screen drawn by the GPU): step 2 of `docs/design/k229-gpu-screen.md` (branch `k229-design-1`) - "measure the composition at 1920x1080 and 2560x1440, with SIMD only if a frame goes over about 2 ms. Every GPU step is compared against this." A measurement: nothing in how the screen is drawn changed.*

*Searched first (`git log --remotes=origin` for k229-measure, compose-bench, composebench, and 1920x1080 in display.rs): nothing had measured a big screen. Entries 147 (K114's `display bench`), 405 (gpu-2), 583 (desktop-17's blend), 928 (display-present-1) and 932 (display-frame-1) measured 1024x768 and 800x600 only.*

## Why

Every number for the composition so far was a 1024x768 screen: a whole frame 0.44-0.61 ms (entries 147, 928). The design note's guess for 1920x1080 was "about 1.3 ms", more with blending and shadows, and nothing had measured it. Before any GPU code, K229 needs the software baseline at the sizes people use, on both screens QEMU gives (the standard VGA's framebuffer, and virtio-gpu 2D with its uploads), so that each GPU step can say what it saved. The design note's rule: if a 1920x1080 or 2560x1440 frame is over about 2 ms, say where the time goes and propose the SIMD or multi-core step.

## What changed

- **`display bench compose`** (`Server::compose_bench`, `user/src/bin/display.rs`): each frame is timed on its own, and each part is printed as the least, the median and the 99th percentile of 201 frames (200 for the drag). The parts are the whole screen composed and presented, the back buffer copied to the screen alone (`Screen::present`), one line of the terminal (a band of its content's width, 18 pixels high), the terminal's whole content (what a scrolling `cat` damages), and the terminal dragged a pixel a frame. Each part runs first with every window solid, then with every window's content translucent (199 of 255, desktop-17's blend), and the opacities are put back afterwards. The first line gives the screen, the desktop (and its scale), the windows, and how much of the desktop their content covers.
  - On a virtio GPU, the driver reports after each part what its uploads cost (TRANSFER_TO_HOST_2D and RESOURCE_FLUSH; parts 10-18, so they don't collide with `bench`'s 0-3).
  - Init's pings are answered after each frame, outside its time (bug 1).
  - It is kept apart from `display bench` (K114), whose lines `deskbench-test.sh` reads and which k229-1 (the cursor plane) extends at the same time.
- **The message:** BENCH followed by one byte, `abi::display::BENCH_COMPOSE` = 1 (TheKernel's `abi`). BENCH alone is unchanged. `idl/display.idl`'s comment for Bench says so, following Info's precedent of a handle the IDL can't express. The comment is the only change: no layout changes, `idl/abi.lock` is untouched, and `make idl-check` passes. The generated `protocols/` and `docs/protocols/display.md` were rewritten by `make idl`. **For TheJat-WSL:** the comment is in `idl/`, which is yours to agree to.
- **The shell:** `display bench compose` (`user/src/bin/shell.rs`, next to `display bench`, and in the usage line).
- **`compose-bench.sh`** (TheKernel, `kernel64/scripts/`, MaK-WSL's, new) and **`make composebench64-test`** (a small Makefile target after `deskbench64-test`; not part of test64, because it is a measurement). Six boots, each on 2 CPUs: QEMU's standard VGA with its EDID saying 1024x768, 1920x1080 or 2560x1440, and a virtio GPU alone at the same three sizes. In each boot, `counter & counter & edit &` opens three windows beside the terminal, Alt+Tab puts the terminal back on top with the focus, and then `display bench compose` runs. `COMPOSE_BOOTS` picks some of the boots, and `TAAJ_ACCEL=tcg` emulates. The test checks that every part was printed, not how fast (entry 105).
- **`gfx/examples/compose_cost.rs`**: the same drawing operations on the host, with no boot: fill, copy and blend of a whole screen, a modelled frame, and a doubled present, at 1024x768, 1920x1080, 2560x1440 and 3840x2160. Run it with `cd gfx && cargo run --release --example compose_cost`. It lets a change to `gfx` be compared before and after in seconds.

## Bugs

1. **The first run was stopped as hung half-way.**
   - **Evidence:** in the 1920x1080 boot, after "translucent, a line of the terminal", the log has `[init] display has not answered for 2 s - stopping it`, then the display restarted (`window 5 "terminal" opened`). The bench never printed its end, and qemu-boot waited out its time.
   - **Cause:** the bench runs about 1,800 frames, and a translucent 1920x1080 frame takes ~5 ms. Init allows a service 2 s to answer a ping, and the display's loop does not turn during the bench. K114's `display bench` is short enough not to hit this.
   - **Fix:** `Server::frames` answers init's pings (`taaj::answer_pings`) after each frame, outside the timed part.
   - **Proof:** every boot since then printed `compose-bench: done` with no `has not answered`. Under TCG a whole frame takes up to 50 ms and the bench runs over a minute; it got through too.
2. **A 5120x2880 boot was meant to compose a 2560x1440 desktop at scale 1, but it ran at 1024x768.**
   - **Evidence:** the boot's log has `framebuffer 1024x768` and `[bochs] the monitor: RHT "QEMU Monitor" (EDID 1.4), no mode of its own`.
   - **Cause:** QEMU's VGA, asked for xres=5120,yres=2880, gives an EDID with no mode the loader takes, so the loader keeps 1024x768. This is not TheTaaJ's bug. It does mean that no screen QEMU offers here composes a desktop wider than 2559 pixels at scale 1. 2560x1440 and up are doubled (K124).
   - **Fix:** the boot was dropped from `compose-bench.sh`, and the script's header says why. A full 2560x1440 composition is measured on the host instead (`compose_cost`).

## Tests

- `make composebench64-test`, KVM. The first full run measured the three VGA boots, then stopped at 5120x2880 (bug 2). With that boot dropped, the three GPU boots ran (`COMPOSE_BOOTS="gpu-1024 gpu-1920 gpu-2560"`), and then the whole final script passed again with all six boots. The tables are from the first two runs. The final run agrees with them within a few per cent at the median. Whole solid frames: VGA 633 / 1586 / 3553 µs, virtio GPU 770 / 1955 / 3911 µs. Translucent at 1920x1080: 4894 µs on the VGA, 5027 µs on the virtio GPU. The p99s wander more (1117 against 935 µs at 1024x768).
- `make composebench64-test TAAJ_ACCEL=tcg COMPOSE_BOOTS="vga-1920 gpu-1920"`: passed.
- Every boot was run under `/tmp/taaj-test64.lock`.
- `cd gfx && cargo test`: 21 passed, and the new example builds. `cd gui && cargo test`: 277 + 4 + 8 passed.
- `make user64` builds with no warnings. `make idl` and `make idl-check` pass.
- Not run: `make test64`. `deskbench64-test` was not run either: `display bench`'s code is unchanged; only a new arm sits beside it in the message match.

## The numbers

All numbers are in microseconds, as least / median / p99, on MaK-WSL (i7-13620H, WSL2) with 2 CPUs in the guest. Four windows were open: the terminal on top, edit (924x512) and two counters (240x110). At 1024x768 their content covers 145 % of the desktop, at 1920x1080 110 %, and at 2560x1440 (desktop 1280x720) 136 %.

**The standard VGA (the loader's framebuffer, write-combining), KVM:**

| Screen (desktop) | Whole frame, solid | Present alone | Whole frame, translucent | A line, solid / translucent | Terminal's content, solid / translucent | Drag a frame, solid / translucent |
|---|---|---|---|---|---|---|
| 1024x768 (1024x768) | 619 / 690 / 935 | 121 / 127 / 156 | 2237 / 2358 / 2735 | 10 / 61 (median) | 452 / 2192 (median; 984x632) | 513 / 3547 (median; p99 659 / 5158) |
| 1920x1080 (1920x1080) | 1438 / **1589** / 2757 | 273 / 287 / 476 | 4548 / **4903** / 6261 | 10 / 60 | 1242 / 4589 (1884x932) | 1440 / 4624 (p99 1806 / 6060) |
| 2560x1440 (1280x720, doubled) | 3411 / **3543** / 4321 | 2785 / **2888** / 3579 | 5079 / 5276 / 6028 | 77 / 133 | 2732 / 4479 (1236x592) | 2951 / 4603 (p99 3640 / 6589) |

**A virtio GPU alone (2D: the display composes into the driver's guest memory, and the driver uploads each change with TRANSFER_TO_HOST_2D + RESOURCE_FLUSH on the other CPU), KVM:**

| Screen | Whole frame, solid | Present alone | Whole frame, translucent | Line / content / drag, solid (median) | The driver: a whole-screen upload, mean (longest) | A line's upload, mean |
|---|---|---|---|---|---|---|
| 1024x768 | 637 / 753 / 1063 | 123 / 129 / 239 | 2206 / 2348 / 2736 | 10 / 467 / 550 | 213 (434) | 45 |
| 1920x1080 | 1819 / **1986** / 2577 | 387 / 458 / 807 | 4744 / **5065** / 6903 | 10 / 1562 / 1737 | 845 (1654) | 39 |
| 2560x1440 | 3694 / **3872** / 4578 | 2872 / 2993 / 3594 | 5165 / 5369 / 6368 | 92 / 3048 / 3248 | 1653 (2177) | 86 |

(Parts 11 and 12, the present alone and the line, are reported in fewer batches than frames. When the driver falls behind, flushes join the next, as gpu-2 meant them to.)

**TCG, 1920x1080** (for The-Jat's machines to compare; median, p99):

| Screen | Whole frame, solid | Present alone | Whole frame, translucent | Line, solid / translucent | Drag, solid / translucent | Upload, whole screen (mean) |
|---|---|---|---|---|---|---|
| VGA | 41822 (48880) | 31549 (35633) | 49277 (53453) | 624 / 718 | 35395 / 43607 | - |
| virtio GPU | 42348 (46938) | 32157 (34858) | 50516 (52959) | 641 / 766 | 36223 / 44952 | 1250 |

**The host, no boot** (`compose_cost`, the same `gfx` operations, median µs, host load about 1):

| Size | fill | copy a whole-screen window | blend it at 199 | a modelled frame (desk, 3 windows, 1 blended, present) | present a half-size desktop doubled |
|---|---|---|---|---|---|
| 1024x768 | 71 | 122 | 879 | 498 | 621 |
| 1920x1080 | 188 | 363 | 2149 | 1498 | 1629 |
| 2560x1440 | 370 | 940 | 3906 | 3536 | 2938 |
| 3840x2160 | 1969 | 3294 | 8862 | 10243 | 6655 |

An earlier run while the host was busy (load 5-6, other boots) gave 1.5-3x these medians and p99s of tens of milliseconds. Host numbers taken under load are noise.

## The decision (the design note's rule: over ~2 ms?)

**Yes, over.** A whole 1920x1080 frame with solid windows is at the line: 1.6 ms median on the VGA, 2.0 ms on the virtio GPU, with a p99 of 2.6-2.8 ms. With translucent windows it is 4.9-5.1 ms. A 2560x1440 screen takes 3.5-3.9 ms, or 5.3 ms with translucent windows, even though its desktop is only 1280x720. So step 2's second half applies. Where the time goes, from the numbers above:

- **The doubled present, at 2560x1440 and up: 2.9 of 3.5 ms.** `gfx::Surface::copy_scaled_at` at scale 2 writes the screen's 3.7 Mpx one pixel at a time, with a counter per pixel, and works out each of a row's two copies separately. That is ~0.8 ns a pixel into write-combined memory, against ~0.14 ns for the scale-1 present's row copies (287 µs for 2.07 Mpx). The host shows the same: 2.9 ms for the doubled present, 0.94 ms for a plain copy of the same pixels. This is the biggest single cost on a HiDPI screen, and it needs no SIMD.
- **The blend, wherever a window is translucent: +3.3 ms at 1920x1080.** About 2.3 Mpx of content are mixed per whole frame. That is ~1.4 ns per blended pixel against ~0.15 ns per copied one, about ten times as much. It is the same on the host: blend 2.1 ms against copy 0.36 ms for 1920x1080. The translucent line shows it too: 60 µs against 10 µs for the same 1884x18 band.
- **The rest of a solid 1920x1080 frame: ~1.3 ms of composition plus 0.29 ms of present.** That is the desk's gradient (a fill per row), the windows' copies (the terminal's 1.76 Mpx, edit's 0.47 Mpx), shadows and frames, all into the back buffer, then the present. On the virtio GPU the same frame is 0.4 ms dearer: its present alone is 458 against 287 µs **(guess: the driver's memory is ordinary cached RAM, so the 8 MiB written each frame passes through the caches, where the VGA's write-combined framebuffer takes streaming writes)**.
- **The virtio GPU's upload is off the display's CPU:** 0.85 ms per whole 1920x1080 frame and 1.65 ms per 2560x1440 frame on the driver's CPU, and 40-90 µs for a line. On one CPU it would add to the frame. Entry 405's numbers were on 1 CPU.
- **TCG** is 25-30x slower, and most of it is the copies: the present alone (an 8 MiB copy) is 31.5 ms. Blending adds only ~8 ms there. **(Guess: TheTaaJ's `memcpy` is `rep movsq`, which TCG runs as a helper an element at a time.)** TCG numbers show whether something works, not how fast it is. Compare ratios, not times.

**Proposed, not built** (for `k229-2`, the design's step 2, in this order):

1. **The scaled present without per-pixel work (S, scalar):** widen each source row once into a scratch row, then copy that row `scale` times with `copy_from_slice`, which is a streaming copy into the framebuffer. **(Guess:** the doubled present goes from 2.9 to about 0.5-0.7 ms, near a scale-1 present of the same 3.7 Mpx, which would bring a 2560x1440 solid frame from 3.5 to about 1.2 ms.**)** The existing test that compares `copy_scaled_at` with the pixel-by-pixel definition (display-present-1, 144 cases) covers it.
2. **`blend` in SSE2, and NEON on AArch64 (S-M):** 4 pixels at a time in 16-bit lanes (`pmullw`), with the exact rounding kept ((t + (t >> 8)) >> 8, t = x + 128), so that `mixing_bytes_two_at_a_time_is_mix_for_every_value` still holds; the scalar `mix_bytes` stays for the tails and other formats. desktop-17 found that compiler-vectorised 16-bit lanes were no faster, so this means hand-written `core::arch` code, measured with `compose_cost` first. **(Guess: 2-4x, a translucent 1920x1080 frame from 4.9 to about 2.5 ms.)** AVX2 stays out until programs are built for it.
3. **Bands on several CPUs (M), only if 1 and 2 are not enough:** a whole-screen damage is split into horizontal bands, each composed bottom to top by its own thread into its own rows of the back buffer. The bands are independent because `compose` already redraws a rectangle from the desk up. This needs threads in the display and is the most work; on a 3840x2160 screen (host: a modelled frame of 10 ms) it would be the step that matters.

Until then, **software composition stays the baseline every GPU step is compared with.** These tables are that baseline: a GPU step reports the same parts at the same sizes with `make composebench64-test`.

## What is still missing

- **No 2560x1440 composition at scale 1 in a boot:** QEMU's VGA gives no mode above 2560x1440 that the loader takes (bug 2), and 2560x1440 itself is doubled. Only the host bench has it (a modelled frame of 3.5 ms). A virtio GPU at 5120x2880 needs 59 MB, more than `DMA_PIECES`' 32 MiB.
- **Composition time isn't split per drawing step inside a boot** (the desk, each window's copy or blend, the shadows, the text). The split above comes from comparing parts and from the host bench. Hooks in `compose` would give it per step, if proposal 1 or 2 needs it.
- **The upload time is the driver's mean and longest per part,** not a p99 per frame, and it is measured on the driver's CPU while the display goes on.
- **Two monitors** (K232, the design's "2560x1440 on two monitors") are not measured: the same parts with `display monitors 2` on a virtio GPU with two outputs would be the next boot to add.
- **The real PC:** the firmware's framebuffer there was uncached before fb-wc-1. The present on real hardware is part B's (M8).
- Run on MaK-WSL only. TheJat-WSL's 24 CPUs and TheJat-VM's TCG would give their own baselines (`make composebench64-test`).

## The goals

- **K229:** the number every GPU step is measured against, at the sizes people use, on both of QEMU's screens.
- **K231 and K232 (the looks, high-DPI):** what translucency and a doubled screen cost today, and the two cheapest ways to make them cheaper.
- **The microkernel's way:** measured inside the display, the service that draws, with init's watchdog still on and still answered.

## Testing note

```
make composebench64-test
make composebench64-test TAAJ_ACCEL=tcg COMPOSE_BOOTS=vga-1920
cd gfx && cargo run --release --example compose_cost
```

Six boots (only the named ones with `COMPOSE_BOOTS`): QEMU's VGA and then a virtio GPU, at 1024x768, 1920x1080 and 2560x1440, each on 2 CPUs. Each boot opens two counters and edit, puts the terminal back on top (Alt+Tab), and types `display bench compose`. The test prints each boot's lines, `solid, the whole screen: least ... us, median ... us, p99 ... us (201 frames)` and the eight others, and on the virtio GPU `gpu: bench part 10:` to `18:`. It checks that they were printed, not how fast.

By hand: `make run64 RUN_SCREEN=1920x1080`, then in the terminal `counter &`, `edit &`, Alt+Tab back to the terminal, `display bench compose`. The terminal goes see-through for a few seconds, slides right and back twice, and the windows end as they were. The numbers are in the log.
