# What lies over a GPU window, drawn on the GPU: shadows and the grip as blended shades, the magnifier's view blitted, and the lock never under a GPU frame (k229-blend-1, K229's step 5 in part)

*Journal entry #NNN · MaK-WSL/desktop, 2026-12-25. On `k229-compose-1` (ae1b05f7f). K229 is MaK-WSL's (mail 579 claims this step). `docs/design/k229-gpu-screen.md` plans it as step 5; `NNN-k229-compose-1.md`'s "Known limits" is where it begins.*

*Searched first (`git log --all -S` for DRAW_VBO in the driver's own streams, TGSI text, "alpha_blend", "shade"): nothing on any branch; the only virgl encoder of draws in the tree is Mesa's, for programs.*

## Why

compose-1 left the GPU's picture of a window opaque and on top of everything the CPU had drawn there except frames, menus and the like. So a window above a GPU window cast no shadow on it, the GPU window's own resize grip was covered, and the magnifier showed the window's stale memory (glspin's, after `--mark-memory`, magenta). Its "Known limits" listed those, the arrow without a cursor plane, and the trusted screens. This step takes them in the order the item gives: (1) shadows and the grip, (2) the cursor, (3) the magnifier and the trusted screen - security first - then (4) shared-memory windows as textures and (5) translucency, each only if sound.

## What was built

### 1. Shadows and the grip over a GPU window: "shades", drawn with blending

**The choice.** The item offered two ways: compose those pieces on the GPU, or BLIT the CPU-composed overlay on top. A BLIT cannot do either: a shadow darkens what is under it, and the grip's lines lie over the window's pixels with the window showing between them. virgl's BLIT has an `alpha_blend` bit (gallium's `pipe_blit_info.alpha_blend`), and virglrenderer 1.x decodes it (`vrend_decode_blit`) - and then never looks at it again: its blitter (`vrend_blitter.c`) has no blend path, only the glCopyImageSubData shortcut checks it (read in virglrenderer's sources, `vrend_renderer.c`'s `vrend_renderer_blit`). So whatever is laid over a GPU window must be a draw.

**The smallest draw that does it.** Both things are, pixel by pixel, one colour with an alpha: a shadow is black at an alpha that depends only on the distance from the window's edge (`gui::compose::shadow_alpha`: 96 at the core, then 92, 80, 61, 34 out to `SHADOW`), and the grip's lines are opaque theme colours. So the display cuts them into **shades** - rectangles of one premultiplied colour each, equal runs along a row joined with the run under them (`gui::compose::shades`) - and the driver draws each as two triangles with its colour in the vertices. No texture, no sampler, no pixels uploaded. One shadow down a window's side is a dozen shades; its corners a few dozen; the grip's lines about forty one-pixel ones.

- **The blend** is premultiplied "over": the screen's pixel becomes `colour + pixel * (1 - alpha)` - for a shadow exactly the display's own `Format::mix(under, black, a)`, `(u * (255 - a) + 127) / 255`: 255 is odd, so the GL's round-to-nearest of `u * (1 - a/255)` never meets a half and gives the same number (host-tested for every u and a); for the grip, its colour.
- **The order** is the CPU's: over a piece of a GPU window, its own grip first (the CPU draws it with the window), then the shadow of each window above it, bottom to top. Two overlapping shadows darken twice, as on the CPU.
- **Only over this batch's blits.** The display makes the shades of each blitted piece, cut to that piece (`Server::gpu_pieces`), so nothing is darkened twice: a place not blitted again keeps what it had.
- **gpu.idl's Shade** (mark 0xFFFFFFF5): place, size and colour in one record, at most 512 a batch (`virtio::blend::SHADES_MAX`); the display sends as many as fit its message and says how many it left out (a shadow missing for a frame - never the window's memory).
- **In the driver** (`virtio::blend`, `three.rs`'s `shade_words`): the compositor's context gets, the first time, a vertex buffer of its own (a 3D buffer with no guest memory behind it: the vertices go in with RESOURCE_INLINE_WRITE, in the stream) attached to that context alone; a blend, a rasterizer, a depth state that does nothing, two TGSI shaders (place and colour passed through - TGSI text, which virglrenderer turns into GLSL; TheTaaJ compiles no shader, the design's rule), the vertices' layout; and a surface of the screen's resource, made again when the screen's resource is. Each batch: the blits, then in the same stream the vertices written, everything bound again, one DRAW_VBO. The screen's resource is drawn in the GL's rows from the bottom, as compose-1's Bugs 6 found for the BLIT: the clip space's top is the screen's top row.

### 2. The cursor

Already done by `k229-1`: on virtio-gpu the arrow is on the device's cursor plane (UPDATE_CURSOR, MOVE_CURSOR on the cursor queue), and the virgl device has it too (`[display] the arrow on the GPU's cursor plane` in every virgl boot). With the plane the arrow is never drawn into the screen, `Screen::arrow_rect` is None, and nothing is cut out of a GPU window for it - compose-1's limit applied only without a plane, which a virtio GPU always has. This step adds the proof: the boot moves the pointer over the GPU window and takes the screen again (Tests). Without a plane (not a virtio GPU) there is no GPU composition at all.

### 3. The magnifier, and the system's own screens (security first)

- **The magnifier** (K127): `present_zoomed` copies the CPU's picture of the view round the pointer, each pixel a square - where a GPU window is, its stale memory. Now `Server::gpu_magnified` blits each GPU window's visible pieces in the view at the view's scale (a monitor's scale times the zoom: up to 9, so `compose::place`'s limit went from 8 to 9 - `SCALE_LIMIT`), with their shades, the magnifier's own big arrow left out. The view's place is worked out once (`zoom_view`) for both. **Not run in a boot** (Tests).
- **The trusted screen and the lock.** The display never blits while the system's own screen is up (`gpu_pieces` says None when `trusted.active()`, as in compose-1), and that screen is drawn over the whole screen, no window showing through - there is no dimmed copy of the desktop on it in this tree (`compose_trusted`; K125's lock in `k125-lock-1`, unmerged, uses the same `trusted`). **But the driver could still draw a GPU frame over it** - Bugs 1: the driver joined messages that came together into one batch and drew it in three passes (every copy, every blit, every shade), so a GPU window's last frame, sent just before the lock, was blitted *after* the lock screen's whole-screen copy that came in the next message, over the lock. Fixed: `Extra::joins` - a message with copies never joins a batch that has blits or shades, nor a message with blits one that has shades; it starts the next batch (`carried`). Host-tested, and tested in a boot with a GPU window drawing frames under the lock (Tests).
- **Screenshots inside TheTaaJ** read the back buffer, so a GPU window in one is its memory. Not changed (no screenshot tool reads the screen on a virgl machine yet); a read back on demand, TRANSFER_FROM_HOST_3D of the screen's resource into its own backing, is the way when one does.

### 4. Shared-memory windows as textures - not built

Weighed and left, because it is not sound yet as a speed-up here: a window's memory reaches the host only through guest memory the device can read. With no IOMMU (the virgl boot has none) that is a CPU copy of the damaged rectangle into the driver's DMA memory - the same copy the display's composition does today, moved to another process; with an IOMMU, `DMA_MAP` of the window's memory read-only as a resource's backing would make the host do the copy (the design's plan, entry 1105), but virtio-gpu behind `intel-iommu` is a setup not tried; blob resources need udmabuf, which this host's kernel lacks. Composing everything on the GPU would also move the frames, backdrop, menus and text to the GPU, a different display. So the measurement asked for (the CPU cost of composing before and after with ordinary windows moving) has no "after" yet. The next step is the IOMMU path, measured against today's copy.

### 5. Translucency - not built (4 is not done). Programs' submits are not fenced either: each submit's answer would then wait for the host's GL, and the driver serves the display's flushes and every program on one thread - a program's long draw would hold the screen. Not cheap.

## Security

- **The lock and the trusted screens cover GPU windows completely.** No blit, show or shade is made while the system's screen is up (as compose-1), and now the driver can no longer draw an earlier GPU frame after it (Bugs 1). The boot takes the screen twice with the system's screen up over a GPU window drawing frames and finds not one pixel of the window's (`glspin-check.py covered`).
- **Shades draw only into the screen.** The driver's vertex buffer is its own, made in the compositor's context and attached to it alone; the compositor's stream names only the screen's resource, that buffer and the bound shares as BLIT sources. The words pass the driver's own stream check with those resources and fail it with either missing (host test). A shade is cut to the screen; its colour is anything the display likes - the display owns the screen anyway.
- **Nothing of a program's reaches another**: shades read nothing; the magnifier's blits are the same Blit records, cut by `place` to the window's own resource.

## Bugs

1. **A GPU window's frame could be drawn over the lock screen.** Found by reading the driver's batching while working out the lock's case (the item asked for the lock to be tested explicitly); not seen on a screen. Evidence: `flushes_loop` receives every message already queued into one batch (`batch` for copies, `extra` for blits) and `flush_composed` draws copies first and blits after; the display's frame with glspin's blits and its next one with the lock's whole-screen copy can both be queued when the driver looks (it serves programs' requests between batches). Cause: the batch kept no order between messages. Fix: `Extra::joins` and `absorb`; a message that would be drawn out of order is carried to the next batch. Proof: the host test (`shades_fit_and_copies_never_join_after_blits`, its mutations caught), and the lock boot (Tests).
2. **Shades would have darkened twice** (found the same way, before any boot): two frames of a window under a shadow in one batch would draw blits, blits, shades, shades - the second frame's shades over the first's. Same fix: blits never join a batch with shades.
3. **Hand mutations: four of 26 slipped through first.** The vertex buffer bound being resource 0, `Extra::is_empty` forgetting shades (the test's batch had other things in it), `SCALE_LIMIT` back to 8 (the test used the constant) and, in `runs`, the check that a run joins the shade right above it (always true: only the last row's shades are open - an equivalent mutant; the check is gone). Tests added for the first three; all 25 caught.

4. **The test's held Shift typed "source /BLEND>TAAJ"** (the first `virgl64-test`, KVM, Intel). Evidence: the shell's line `source /BLEND>TAAJ` and "no such file"; "source /" typed as it should be, Shift pressed from the next key on. Cause (worked out from the timing - QEMU's source was not reachable from here to confirm it): QEMU's `sendkey KEY MS` queues the key's down, a wait of MS, its up - and then a second wait of MS; a sendkey sent while that queue is still waiting is put behind it. The test held Shift twice, 5 then 4 seconds, with the pointer's moves between: the second Shift came down at 10 s, after `qemu-boot.sh` (which waits MS, once) had gone on to type - the keys it types go through QMP, not that queue. compose-1's two holds were the same bug waiting: the second was sent about 8-9 s after the first, as long as starting glspin took. Fix: the pauses hold Stop, a media key the keyboard's decoder drops (`input::Decoder::feed`), so a hold that comes late types nothing (`tools/virgl-test.sh`). Proof: the next boots (Tests).

## Tests (only what was run)

- **Host:** `cd virtio && cargo test --release`: 97 pass, among them `blend::` 4 - a shade covers exactly its pixels (each edge within 1e-3 of a pixel at four screen sizes, worked back through the viewport as the GL does), the colour premultiplied and the GL's blend equal to `mix` for every channel and alpha, the records there and back and cut to the screen, the pipeline's, surface's and draw's words passing `virgl::check` with the screen and the vertex buffer and refused without either, sizes and the most shades fitting a stream with the most blits - and `compose::shades_fit_and_copies_never_join_after_blits`. `cd gui && cargo test --release compose`: 5 pass, the new two: the shades of a grip and five shadows (one over the grip, two overlapping) laid with the GL's blend give exactly the CPU's picture on five pieces, and one shadow's shades are exactly its pixels, its row pinned to 96, 96, 96, 92, 80, 61, 34, 0. The whole of `cd gui && cargo test --release` (327 and the integration tests) - its toolkit lock check failed first on `toolkit::grip_colour`, the grip's pixels that `draw_grip` and now the display's shades share: the display's own drawing, not an application's, so it is listed beside `draw_grip` among the lock's exceptions (`gui/tests/toolkit_api.rs`), not added to the toolkit's interface. `make idl` and `make idl-check`.
- **Hand mutations:** 25 (26, one equivalent removed), each applied alone to `virtio/src/blend.rs`, `virtio/src/compose.rs` or `gui/src/compose.rs`, the tests run, the file put back (`blend-mutate.py` in the scratchpad): all caught.
- **`glspin-check.py`'s new checks on made pictures**: `shadow` finds a made shadow on 170 rows and refuses the same picture without it; `covered` refuses a picture with the clear colour and passes one without. `compare` now checks the grip: compose-1's own last GPU picture (wt-img's `virgl64.log.gpu.ppm`) fails it ("the grip's lines 39 apart"), softpipe's against itself passes.
- **Builds:** `make user64` and `make user-aarch64`, no warnings. `make mesa64` (this tree's first).
5. **A GPU window redrawn in pieces showed the wrong rows of its picture** (compose-1's, found by this step's shadow boot: the first `virgl64-test` that redraws part of a GPU window). Evidence: `build/virgl64.log.shadow.ppm` - glspin's cube with a stepped edge in three terminal lines' height under the smaller window, where the terminal behind printed `source`'s lines. Matched row by row against softpipe's picture: the window's rows 214-233 showed its rows 226-245, rows 234-273 showed 206-245 - each piece the rows `480 - src_y - h ..` (a 40-row piece at 214, then a 40-row one at 234 drawn over half of it), not `src_y ..`. Cause: `virtio::compose::place` put the source box's y at `height - src_y`, taking the window's texture to be stored from the bottom as GL counts; what virglrenderer reads is the rows ending at the box's y counted from the top. For a whole window the two are the same row (480), and compose-1's boot only ever blitted whole windows. Fix: the box's y is `src_y + h` (its height still negative); the host test checks two pieces one under the other read their own rows and meet, and every record of the grid reads from its own `src_y`. `glspin-check.py shadow SOFT PICTURE` now also compares the GPU window's rows below the smaller one and its shadow with softpipe's: on this boot's picture it says "48 of 266 rows not softpipe's (window rows 214 to 273)", on the earlier pictures of whole windows it passes. Proof: the boots after the fix (Tests).

- **Boots** (each `flock /tmp/taaj-test64.lock nice -n 19 make ...`, KVM):
  - `virgl64-test`, Intel UHD (d3d12): failed first (Bugs 4: the held Shift), then passed with the shadow check as it was then - and its picture showed Bugs 5; with the fix and the stricter check it failed once more only on the check's own guess of where the smaller window ends (fixed: the shadow's end found down a column), then **passed**: the pointer over the GPU window 269 of 307,200 pixels from softpipe's (8 on edges, the rest by 1), 0 magenta, the grip's lines 0 apart; the shadow on 111 rows as the CPU draws it; the 268 rows below as softpipe's; the lock's screen twice with no pixel of glspin's.
  - `virgl64-test TAAJ_GPU_ADAPTER=NVIDIA` (RTX 5050): **passed** (4,329 pixels apart, 155 on edges, the rest by 1 - the NVIDIA's own rasteriser, as compose-1 saw; every other check as on Intel).
BOOT-MORE

## The numbers

glspin's 200 frames in a window kept on the GPU, `virgl64-test`'s own last run, KVM, 2 CPUs. Every one of those frames is now a batch with the grip's 39 shades (one pixel each: its lines are diagonal) drawn after the blit - the pipeline bound again and one DRAW_VBO a batch.

| The host's GL | glspin drawn / shown a second / to screen | the driver: copies to the fence's answer, a batch | compose-1's (its journal) |
|---|---|---|---|
| d3d12 Intel UHD | 829 µs / 82 / 4,821 µs | 4,062 µs (228 batches) | 766 / 80 / 5,170; 4,645 (219) |
| d3d12 NVIDIA RTX 5050 (host load 8.7: softpipe in the guest at 11 ms a frame, 4 times its usual) | 2,856 µs / 63 / 8,861 µs | 7,483 µs (210) | 527 / 89 / 3,942; 4,280 (207) |
| llvmpipe, the host's CPU | 1,178 µs / 90 / 3,573 µs | 2,461 µs (273) | 1,497 / 80 / 5,227; 4,451 (230) |

The draw costs nothing that shows: on Intel and llvmpipe the batches' time to the fence is the same as or less than compose-1's (the host's round trip, not the draw); the NVIDIA run was on a host loaded by other boots, every number of it slower, softpipe's in the guest too, so it says nothing about the draw. The first GPU window's batches, where the shades' pipeline is made and the host compiles its two shaders, took 11.6 ms each (11 batches, Intel), as compose-1's first blits did.

## Testing note

Needs a host that runs QEMU's `virtio-gpu-gl-pci` (`make gpu-host-check`) and Mesa built once (`make mesa64`).

```
make virgl64-test
make virgl64-test TAAJ_GPU_ADAPTER=NVIDIA
make virgl64-test TAAJ_GPU_DRIVER=
```

**In the output**

| Look for | You should see |
|---|---|
| `Over the GPU window, on the GPU (k229-blend-1):` | `the pointer over it: the GPU-composed window ... 0 magenta; the grip's lines 0 apart` |
| `a shadow over the GPU's window as the CPU draws it` | on 60 rows or more, no magenta |
| `the system's screen covers everything` | twice: no pixel of glspin's under the lock's screen |
| `[gpu] 3D: the compositor's vertex buffer made` | once, in the log |
| `virgl64-test passed` | at the end |

The pictures are `build/virgl64.log.{soft,gpu,cursor,shadow,lock}.ppm` (and `b` copies). By hand: `make run64 TAAJ_GPU=yes`, start `glspin` in the terminal, open a smaller window over it (or snap the terminal to the left half with Super+Left and click it): its shadow falls on the cube's window; Ctrl+Alt+L puts up the system's screen, and nothing of the cube shows through.
