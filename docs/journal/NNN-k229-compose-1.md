# The frame stays on the GPU: a window's pixels as a GPU resource, blitted into the screen by the host, the frame answered after the host's fence (k229-compose-1, K229's steps 3-6)

*Journal entry #NNN · MaK-WSL/desktop, 2026-12-25. On `k229-virgl-1` (68b4c367f) with `window-frames-1` (1cb3091e6, the frame callbacks) merged in. K229 is MaK-WSL's (mail 559 claims this step). `docs/design/k229-gpu-screen.md` plans the steps; `NNN-k229-virgl-1.md`'s "still missing" list is where this begins.*

*Searched first (`git log --all -S` for SET_SCANOUT with a 3D resource, RESOURCE_FLUSH fenced, "compositor", `taaj_window_buffer`, `OSMesaTaaj`): nothing on any branch beyond virgl-1's driver and window-frames-1's frame answers.*

## Why

After `k229-virgl-1`, a program draws with the host's GPU, but every frame then comes back: OSMesa copies the 640x480 picture from the host's GL into the program's memory (1.2 MB a frame, across d3d12 from the Windows GPU on this laptop), the display composes it on the CPU, and the GPU driver copies the composed rectangle to the host again. virgl-1's numbers showed that copy back is what made the GPU slower than softpipe for glspin. This step keeps the frame where it was drawn.

## What was built

The whole thing in one sentence: the program shares the texture it draws into, the display binds it to the window, and the driver's own virgl context BLITs it into the screen's resource on the host, after the display's CPU picture of everything else is uploaded, and answers the frame once the host's fence says the screen was flushed.

### Step 3: a window's pixels can be a GPU resource (the capability)

- **`gpu3d`'s Share** (`idl/gpu3d.idl`, request 7): the program names one of its own resources; the driver checks that it is one it made for this connection and that it is a picture it can blit from (a 2D or RECT texture with the render-target bind, one level deep, one sample, at most 32768 a side), and answers with a **share number** and a **proof**: a handle to the sending end of a channel the driver makes for that share and whose receiving end it keeps (rights SEND|DUPLICATE|TRANSFER only - the holder cannot read what is sent on it). The same resource shared twice gets the same number; a number is never given to anything else (`virtio::compose::Shares`, host-tested).
- **window.idl's Buffer** (request 22 - 19 at first, moved by k229-blend-1: desktop-k232's Scaled is 19; `taaj::window::Window::buffer`, C `taaj_window_buffer`): the program hands the display the share number and the proof. The display answers **Buffered** (0 composed from the GPU, 1 its memory, 2 refused, 3 gone).
- **gpu.idl's Bind** (display to driver, the private channel): the display passes the proof on, with its window's number. The driver **checks the proof itself**: it reads away whatever is queued on its receiving end, sends a fresh random 16-byte word on the handle it was given, and takes it only if that word arrives on its own receiving end. The kernel has no "are these two handles the same object" call; this is how a driver recognises a handle it gave out. Only then is the program's resource attached to the compositor's context (`CTX_ATTACH_RESOURCE`) and the window bound; the answer **Bound** says so, or why not (no such share, not proven, bound to another window, no context, no 3D).
- **Mesa** (`ports/mesa/patches/06-gpu-compose-taaj.patch`): two calls of TheTaaJ's own in `GL/osmesa.h` - `OSMesaTaajShareFront` (the current buffer's colour texture, through the virgl winsys's new `virgl_taaj_share` and `resource_get_handle` for its number) and `OSMesaTaajKeepOnGpu` (glFinish's copy back, `flush_front`'s `osmesa_read_buffer`, skipped).
- **glwindow** (`ports/mesa/glwindow.c`): when Mesa draws with virgl, after the first frame at a size it shares the texture and asks Buffer; on Buffered 0 it stops copying back. Until then, and whenever the display says refused or gone, the frame is copied into the window's memory as before - the window always shows the last frame. After a resize a new texture is shared after its first frame. `TAAJ_GLWINDOW_READBACK=1` never shares, to measure one against the other. `taaj_glwindow_on_gpu` says which.

### Step 4: the display composes on the GPU

A hybrid, deliberately: **the display still composes everything on the CPU as before**, and the GPU then BLITs the visible parts of each GPU-bound window over that picture, in the driver's own virgl context ("gpu3d compositor (the display)"), straight into the screen's resource. In virgl mode QEMU's 2D screen resource already is a virglrenderer GL texture, so it can be attached to that context and blitted into.

- `gui::compose::visible` cuts a window's damaged content into the pieces nothing is drawn over: the frames of the windows above it, the menu, the task list, the notices, the drag label, the outlines and the arrow drawn into the screen. At most 16 pieces; past that the window is drawn from its memory for that frame (never wrong, only stale - see the limits).
- A damaged rectangle drawn wholly by one GPU window is not composed on the CPU and not copied to the host at all: only blitted and flushed.
- Each piece goes to the driver as a **Blit** record (window, screen place, source place, size, scale). The driver clips it to the window's resource and to the screen (`virtio::compose::place`, host-tested: no place ever reaches outside either), flips it (a GL render target's row 0 is the picture's bottom, the screen's row 0 its top: a negative source height), and encodes virgl's BLIT (`virtio::compose::blit`), whose words pass the driver's own stream checker with both resources the compositor's (host-tested, and refused if either is not).
- The batch, in the driver: the CPU's copies (TRANSFER_TO_HOST_2D), waited for; then all blits in one SUBMIT_3D; then the RESOURCE_FLUSHes.

### Steps 5 and 6: the scanout from that resource, and the host's fence

- The screen's resource is the one QEMU scans out already (SET_SCANOUT at layout), so the blits land in what is shown; RESOURCE_FLUSH shows them. A **Show** record covers a rectangle drawn only by the GPU (nothing copied).
- **Fenced**: the batch's last RESOURCE_FLUSH carries VIRTIO_GPU_FLAG_FENCE with a fence id; QEMU answers it only after the host's GL fence for the work before it has signalled. The display's **Present** record asks for that; the driver answers **Presented(serial, time)** after the fence's answer.
- **window-frames-1's Shown** is then held: a GPU window's frame answer (`Frame` → `Shown`) waits in the display (`gui::compose::Held`) until a Presented with its serial or a newer one (wrapping) arrives - or half a second passes, so a lost answer or an ended driver never stops a program's frames.

### What does not change

- The software path: without a 3D device the driver answers Bound "no 3D", glwindow never asks (its renderer is softpipe), and nothing new is sent. `mesa64-test` and `gui64-test` run without the device.
- A display started again (its Hello) unbinds every window in the driver. A driver started again ends the display's channel: the display drops its blits and shows memory until the next driver answers; glwindow is told "gone" and shares again.

## Security

- **One program's resources never reach another's context except through the display's explicit share.** A resource is attached to the compositor's context only on a Bind whose proof the driver checked (above); the compositor's context is the driver's own, and only the display can send Bind (the private channel). A program cannot bind its resource to another program's window: the display binds a share only to the window of the connection that sent Buffer. A program that passes its proof to another program shares its own picture, which it could have sent as pixels anyway.
- **A share number is no capability.** Numbers are guessable; the proof is the handle. A proof copied by its holder still proves only that share.
- **The blits are checked like any stream**: `virtio::compose::blit`'s words go through the same `virgl::check` path as programs' streams (host test), with the compositor's own resources.
- **Closing frees.** A window closed: the display sends Unbind, the driver detaches the resource from the compositor's context. A resource destroyed by its program, or its connection closed (the program ended): the share is forgotten, detached, its proof channel closed, and the display told Unbound (with the share's number, so a stale answer after a rebind is ignored); the display then draws the window from its memory, and glwindow is told "gone". The resource itself is the program's and is freed with its context, as in virgl-1.
- **Opaque only.** GPU windows are blitted without blending; nothing of another window is read through them.

## Known limits (left for later steps)

- **Shadows and the grip over a GPU window**: an opaque blit cannot darken, so the shadow of a window above it, and the window's own resize grip, are covered by the GPU's picture (the grip still resizes). k229-blend-1 draws them on the GPU.
- **The magnifier, the trusted screen's dimmed copy and screenshots inside TheTaaJ** read the window's memory, which is stale once its frames stay on the GPU.
- **Without a cursor plane**, the arrow's box over a GPU window shows memory for that frame.
- **Programs' submits stay unfenced**: only the display's batch is fenced. glFinish still waits for the driver's answer to each submit.
- **Translucent windows, fades and scaled shared-memory windows on the GPU**: k229-blend-1 and later; the display's own composition stays the CPU's.

## Bugs

1. **The screen could not be taken with the monitor's `screendump` once the GPU showed it.** Evidence: the first `virgl64-test` boot ran every glspin step (the window bound, `[glspin] kept on the GPU`, the three timed runs) and failed `glspin-check: cannot read build/virgl64.log.softb.ppm`; no picture was written at all, not even qemu-boot's own final `virgl64.log.ppm` - and none was in virgl-1's boots either (nobody looked). Cause: QEMU 10.2's `qemu_console_surface()` (ui/console.c) returns the surface only for `SCANOUT_SURFACE`; with VIRGL the scanout is a GL texture (`SCANOUT_TEXTURE`), so `screendump` answers "no surface" - an answer qemu-boot throws away. A paused QEMU with the same device, before any scanout, does write one (checked). Fix: the pictures are taken over VNC: `-display egl-headless` reads each flushed GL scanout back into the console's 2D surface for VNC (its `egl_scanout_flush`), so `tools/vnc-grab.py` (new, a small RFB client: no password, raw 32-bit pixels) reads what the host's GPU composed. `virgl-test.sh` adds `-vnc unix:LOG.vnc` and grabs once glspin's line is in the log, during a pause a held Shift gives. Checked against a paused QEMU (640x480 written). Proof: Tests.
2. **glspin's rates per second were the boot's age, not the run's.** Evidence: `200 frames, 640x480: 12084 us a frame drawn (82 a second), 2 frames a second presented, 2 shown (200 shown, 0 discarded)` - 200 frames shown in a run of about 3 s. Cause: `since`, the start of the wall-clock measure, was set only when `g` or `t` was pressed; started without `--still`, it stayed 0, so the run was measured from the boot (window-frames-1's code; its test always pressed `g`). Fix: `since` starts at the first frame. Proof: the next boot said 68, 54 and 64 frames a second presented for the same three runs.
3. **The cost of composing a window on the GPU was never said, and its share's end not logged.** Evidence: no `while window N was composed on the GPU` line in the first boot. Cause: the driver said it only on the display's Unbind, but glspin's process ends before the display closes its window: the share goes when Mesa destroys the texture (or the context closes), and the display is told Unbound - the usual end, which said nothing. Fix: the driver says `window N's share K gone (why)` and the costs when a share goes with its resource. Proof: the second boot's `window 3's share 1 gone (its resource destroyed): out of the compositor's context, the display told` and `while window 6 was composed on the GPU: 207 batches with blits, 8509 us each ...`. (The test's first pattern asked for "its program's context closed" - Mesa destroys its texture before closing, so the reason is "its resource destroyed"; the check now takes either.)
4. **Two hand mutations slipped through my host tests.** Of 19 (each applied alone on the file, the tests run, the file put back, `compose-mutate.sh` in the scratchpad), two were not caught: `Shares::forget` matching a resource number of any context (the test never had two contexts with the same resource number - numbers are each context's), and `place` taking scale 9 (the test's place at scale 9 was off the screen anyway, so it was refused for that). Fixed: a second context's share of the same number is forgotten without touching the first's; scale 8 at (0, 0) is placed and scale 9 there refused. Both then caught; all 19 are.
5. **The test script found `vnc-grab.py` in the wrong directory** (second boot): `can't open file '.../kernel/kernel64/tools/vnc-grab.py'` - `HERE` in virgl-test.sh is the kernel's scripts directory, not the tree's. Fix: the tree's root from the script's own place. (The boot was otherwise complete and gave the numbers below.)
6. **The GPU's picture of the window landed 90 rows too high.** Evidence: the third boot's pictures, taken over VNC at last: softpipe's window at (201, 173) as the CPU composes it; the GPU-composed one's clear colour spanning `640x570 at (233, 115)` - the upright cube drawn over its own title bar and the terminal above, and under it the bottom 90 rows of the window as the CPU had last composed it (the tip of an earlier cube). The window's content was at y 205 of the 800-row screen: 800 - 205 - 480 = 115. Cause: QEMU creates the screen's resource with VIRTIO_GPU_RESOURCE_FLAG_Y_0_TOP, and virglrenderer takes a BLIT's destination box on such a resource in GL's rows, counted from the bottom; it moves the box and does not turn the picture (the cube came out upright, from the source's own reversal). `place` gave the destination's y from the top. Fix: `place` counts the destination's y from the screen's bottom (`screen height - y - height`); its tests say so, and the grid test checks that the box's last row is the place's top for every record. A mutation putting the old y back is caught. Proof: Tests (the next boots).

## Tests (only what was run)

- **Host:** `cd virtio && cargo test --release`: 92 pass, the 10 new `compose` ones among them - share numbers (one per resource, never given again), a bind needing the number and the proof, taken by another window refused, unbinding keeping the share, forgetting by context and resource (and only that context's), a closed context taking all its shares and no others, the table filling up, places cut to the resource and the screen at every scale and refused out of range, a grid of 248,832 records none reaching outside either resource (the destination counted from the bottom), a BLIT's words passing `virgl::check` with both resources owned and refused with either not, the records there and back, the batch's extras keeping the newest serial and joining shown rectangles when full. `cd gui && cargo test --release`: 325 pass, `compose::` 3 of them (pieces exactly what is not cut, the piece limit, held answers released by their serial, a newer one, or the timeout - wrapping). The protocol tests for `Buffer` and `Buffered`. `make idl-check`.
- **Hand mutations:** 20 (19, then the destination's y after Bugs 6), each applied alone to `virtio/src/compose.rs` or `gui/src/compose.rs`, the tests run, the file put back: all caught, after the two of Bugs 4 got tests.
- **`glspin-check.py compare`** checked on made pictures: a window moved and off by 1 passes; one magenta pixel, one pixel 20 apart off the edges fail; a column of edge pixels passes.
- **Builds:** `make user64` and `make user-aarch64`, no warnings. `make mesa64` with patch 06 (built in place with ninja, the stamp set to the final patches; patch 06 checked to apply to the files patches 01-05 give). glspin and glwindow compile under TheTaaJ's warnings as errors.
- **`make virgl64-test`** (KVM, 2 CPUs, `virtio-gpu-gl-pci`, egl-headless; each passed in one boot, after the failing ones of Bugs 1, 3, 5 and 6):
  - **d3d12 on Intel (the default)**: the GPU-composed window, at (233, 205), against softpipe's composed on the CPU: `269 of 307200 pixels differ, by at most 150; 8 of them on an edge, the rest by at most 1; 0 magenta` - exactly what virgl's headless frame gives against softpipe's, so the blit and the screen added nothing. The share bound, `[glspin] kept on the GPU`, the shares gone and the costs said, virglcheck's 32 checks as before.
  - **`TAAJ_GPU_ADAPTER=NVIDIA`**: `4329 of 307200 pixels differ, by at most 150; 155 of them on an edge, the rest by at most 1; 0 magenta` - again the headless frame's own numbers.
  - **`TAAJ_GPU_DRIVER=` (llvmpipe)**: `2 of 307200 pixels differ, by at most 150; 1 of them on an edge, the rest by at most 1; 0 magenta`.
  - The picture (Intel), looked at: the glspin window with its title bar, the cube upright and in place; the grip's lines covered by the GPU's picture (Known limits).
- **`make gui64-test`** and **`make mesa64-test`** (no 3D device: the software path): both passed. mesa64-test: glspin's window to the pixel as before (hash 13dcec1ab5bdce42), its 200 frames `drawn on the CPU (softpipe)`, 100 shown a second. gui64-test said `qemu-boot: never saw "[counter] window" after the last key` and wrote a stall report after its last key, and still passed every check; the same report (6,746 bytes) is in four other trees' gui64 runs (TheTaaJ-sched's of 2026-12-18, wt-k212, wt-kms and wt-m5 today), so it is not this branch's - written down, not chased here.

## The numbers

glspin, 640x480, a spinning cube, 200 frames in a window; KVM, 2 CPUs; one boot each. "Drawn" is the program's own time for a frame (draw and present; with the copy back that includes the 1.2 MB copy from the host's GL). "Shown a second" is the display's frame answers: window-frames-1 paces glspin by them. "To screen" is the mean from present to the display's `Shown`. The host: 16 CPUs; the load average when each boot began.

| The host's GL (load) | softpipe in the guest: drawn / shown a second / to screen | virgl, copied back (as before) | virgl, kept on the GPU | the driver: copies to the fence's answer, a batch |
|---|---|---|---|---|
| d3d12 Intel UHD (4.9) | 5,658 µs / 91 / 2,397 µs | 6,077 µs / 96 / 1,657 µs | **766 µs** / 80 / 5,170 µs | 4,645 µs (219 batches) |
| d3d12 Intel, an earlier boot (1.8) | 2,349 / 102 / 1,959 | 3,224 / 99 / 1,972 | **645** / 84 / 4,602 | 4,334 (222) |
| d3d12 NVIDIA RTX 5050 (0.4) | 2,748 / 101 / 2,001 | 7,556 / 98 / 1,867 | **527** / 89 / 3,942 | 4,280 (207) |
| llvmpipe, the host's CPU (4.7) | 4,223 / 100 / 2,200 | 5,220 / 87 / 2,546 | **1,497** / 80 / 5,227 | 4,451 (230) |

What they say:

- **The copy back was the cost, and it is gone.** Kept on the GPU, a frame costs glspin 0.5-0.8 ms on either GPU - 8-14 times less than copied back, and 4-5 times less than softpipe drawing it in the guest. The NVIDIA card, dearest to read back from (7.6 ms), is cheapest once nothing comes back. Even llvmpipe, the host's CPU, is 3.5 times cheaper than the copy back.
- **The frames shown a second did not rise; they fell a little (80-89 against 87-102).** Each frame now waits for the host's fence: the display's batch to the fence's answer takes 4.3-4.6 ms on every GL, against about 2 ms for the unfenced path's answer, and glspin draws its next frame only after the answer (window-frames-1's pacing). The fence's time is the same on llvmpipe and both GPUs, so it is QEMU's, not the GPU's: QEMU's virtio-gpu-gl polls the renderer's fences on a timer (not measured further here). With the frame answer after the fence, the display says "shown" when the picture is really on the host's screen - before, it said so when the copy was queued.
- **The CPU spared is the gain today**: glspin's own time per frame and the guest's copies. A program drawing more than this small cube would be bound by the fence's latency, not the CPU; pipelining (the next frame drawn while the host shows this one, a second texture) is the step that would raise the rate.
- First frames on the GPU cost more (the host compiles shaders and the first batches with blits took 19-22 ms each).

## Testing note

Needs a host that runs QEMU's `virtio-gpu-gl-pci` (`make gpu-host-check` says) and Mesa built once (`make mesa64`).

```
make virgl64-test
make virgl64-test TAAJ_GPU_ADAPTER=NVIDIA
make virgl64-test TAAJ_GPU_DRIVER=
```

**In the output**

| Look for | You should see |
|---|---|
| `The screen composed on the GPU` | `the GPU-composed window (640x480 at ...) against softpipe's ...: N of 307200 pixels differ ...; 0 magenta` - N as the headless comparison above it says |
| three `[glspin] 200 frames` lines | ending `drawn on the CPU (softpipe)`, `virgl, copied back`, `virgl, kept on the GPU`; the last with the smallest "us a frame drawn" |
| `[gpu] 3D: while window N was composed on the GPU` | hundreds of batches, a few ms each to the fence's answer |
| `virgl64-test passed` | at the end; `virgl64-test skipped: ...` on a host without the device |

The screen's pictures are `build/virgl64.log.soft.ppm` and `.gpu.ppm` (taken over VNC: QEMU's `screendump` has no surface for a GL scanout). By hand, `make run64 TAAJ_GPU=yes`, then `glspin` in its terminal: the cube turns with nothing copied back (`[glspin] kept on the GPU` in the log); `TAAJ_GLWINDOW_READBACK=1 glspin` copies each frame back, as before.
