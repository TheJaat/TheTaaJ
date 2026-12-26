# The screen drawn by the GPU (K229): what exists, the options, a staged plan

*Design note · MaK-WSL, 2026-12-19, branch `k229-design-1` (on `mak-1222`, unmerged) · for TheJat-WSL's review before any code. The display and the GPU drivers are MaK-WSL's (the `desktop` and `devices` lanes); every IDL change below is TheJat-WSL's to agree. **Step 1 is built** (`k229-1`, unmerged, journal `1106-k229-1.md`); nothing after it yet. Guesses are marked **(guess)**.*

## The item, and what needs it

- **K229** (`docs/items/era-19.md`): "the display composes windows on the GPU - virtio-gpu's 3D (virgl) in QEMU first, then the real cards of K217; the CPU draws only what changed. First of this list: the looks, video and high-DPI below need it."
- **M8** (`docs/milestones.md`): "a web browser runs on a desktop drawn by the GPU". The user's manual test there names two monitors and a web page with images.
- **K235, the browser, "second, after K229"** (`docs/browser.md`): step 1 (NetSurf, and TheJat-WSL's own `browse`, entries 411, 416, 418, 875, 898, 900) draws on the CPU into its window. It needs from K229 only that scrolling a full-screen window is cheap. Step 2 (Servo's WebRender) needs K230: OpenGL in the program.
- **K230, OpenGL and Vulkan** (`docs/gl.md`): `gl` is a software rasteriser in the program (gl-1, gl-2, entries 410, 420). Its next paths are Mesa's llvmpipe, then virgl and venus over virtio-gpu, then real cards. K230 needs from K229 a way for the display to compose **a GPU resource a program drew into**, not only pixels in memory.
- **K232** (high-DPI, monitors) and **K231** (looks: translucency, shadows, animations) are the work that gets dearer on the CPU as screens grow.
- **K217** (real cards) is the hardware K229 runs on outside QEMU.

## 1. What exists today

### The composition, on the CPU (`user/src/bin/display.rs`, `gfx`, `gui::desktop`)

- Every window's pixels are **a memory object the program made**. It is handed over at OPEN (`idl/window.idl`, reply `Open`, `handle memory`) and the display maps it **read-only** (`Client::image`, display.rs). The program may write while the display reads: the worst is a torn frame, drawn right at the next damage. Only the owner can write its window. That rule must stay.
- **Damage:** `gui::desktop::Damage` keeps up to four rectangles. A fifth joins the pair whose union wastes the fewest pixels; rectangles that mostly overlap are joined (gpu-2, entry 405).
- **Compose:** a damaged rectangle is drawn again bottom to top into a back buffer the size of the screen (`Server::compose`): the desktop and wallpaper, each window's frame and shadow (desktop-10, entry 537), its content copied or, if translucent, blended (`gfx::Surface::blend`, desktop-17, entry 583: 16 steps, floor 135), then the menus, notices, drag label, and the arrow. The top window that covers the whole area is copied alone.
- **Present:** `Screen::present` copies each monitor's part of the back buffer to its part of the framebuffer, at that monitor's scale (`gfx::Surface::copy_scaled_at`, desktop-6, entry 408).
- **Pacing:** damage that arrives in a tick that was already drawn waits for the next tick (100 a second), except the first after a quiet tick, the pointer, animations and the magnifier (display-frame-1, entry 932).

**The numbers** (all KVM on MaK-WSL, the display one thread):

| What | Number | Entry |
|---|---|---|
| One composition of the whole 1024x768 screen (compose + present) | median 557 µs before display-present-1; **0.44-0.61 ms** after (best 0.39-0.43) | 147, 928 |
| Present alone (back buffer to framebuffer), 1024x768 | 2.0-3.1 ms before, **0.12-0.17 ms** after | 928 |
| A 3 MiB memory copy, same boot | 0.12-0.22 ms | 928 |
| A window dragged a pixel at a time | 1110-1128 frames/s (800x600 virtio GPU: 4741-4770 frames/s) | 147, 405 |
| Key to screen, four busy programs, 1 CPU | median 227 µs, worst 536 µs (later 258-373 / 492-1770) | 147, 932 |
| `cat` of 300 differing lines: the display's CPU | 29-37 ms before, **8-9 ms** after the tick pacing | 932 |
| A printed line: the display's share | ~1.8 ms before, **~0.55 ms** after | 928 |
| Whole 800x600 composition (virtio GPU boot) | 222-233 µs | 405 |

So on a 1024x768 screen the CPU is not the bottleneck today: a whole frame is ~3 % of 16.7 ms. The cost grows with pixels and effects. A 1920x1080 frame is 2.6 times the pixels, 3840x2160 is 10.5 times: **(guess)** about 1.3 ms and 5-6 ms a whole frame at the same speed, more with blending and shadows over large areas. Nothing has measured a big screen yet.

### The screen's memory

- **The firmware's framebuffer** (UEFI GOP or the loader's VESA mode), given by the kernel to init, by init to the display. Write-combining on the PC since fb-wc-1 (entry 931; it was uncached under the firmware's MTRRs, estimated 15-30 ms a whole-screen present on a real PC - not measurable here).
- **`bochs`** (gfx-bochs-1, entry 612): QEMU's standard VGA, a modesetting driver. Its BAR 0 is the whole video memory, write-combining since fb-wc-2 (entry 933, `kernel/kernel64/src/display.rs`, `video_memory_bar`). A new mode: init restarts the display on the new screen.
- **`gpu`** (`user/src/bin/gpu.rs`, `virtio/src/gpu.rs`; virtio-gpu, entry 235): virtio-gpu **2D only**. One resource, backed by guest RAM in pieces (`DMA_PIECES`, up to 32 MiB, desktop-6, entry 408), every enabled scanout side by side in it, each scanout its rectangle. The display composes into it as into any framebuffer, then sends the driver the changed rectangles on a private channel (not in `idl/`: x, y, w, h as u32s, `BATCH_MAX` 8). The driver queues a TRANSFER_TO_HOST_2D and a RESOURCE_FLUSH per rectangle, notifies once, fences the last (gpu-2, entry 405). Restarted by init with its memory kept (desktop-8, entry 413). Screen off when idle (power-1). Its pin and MSI-X (gpu-pin-1/2, entries 713, 714). Each monitor's EDID (edid-2, unmerged in `mak-1222`).
- **Measured on that path** (entry 405, 800x600, 1 CPU, KVM): a batch of many small changes 120-134 µs (longest 594-706); a whole screen 220-341 µs; two far corners now copy 1,024 pixels, not 960,000; a drag 797,736 pixels where it was 3,535,632.
- **Real cards:** none driven. gfx-intel-1 (entry 611) only names the card and its stolen memory; its design note orders the work: QEMU's displays as the model, then Intel generation 9 (first step: keep the firmware's mode, only point the primary plane at our buffers), then AMD, NVIDIA last; and the IOMMU's needs on Intel (several units, RMRRs).
- **AArch64:** the run targets and tests use `ramfb` (Makefile, `run-aarch64-screen`); `gpu` builds for AArch64 and has a single-object path for virtio-mmio (desktop-6). QEMU's `qemu-system-aarch64` here offers `virtio-gpu-gl-device` and `-pci`.

### What K229's first step already found (entry 405)

- **virgl cannot run on MaK-WSL as QEMU is started:** `-display egl-headless` stops with `egl: no drm render node available`. Checked again for this note: no `/dev/dri` here, only `/dev/dxg` (WSLg's GPU). Entry 405 says TheJat-VM's VMware has none either.
- **A resource per window does nothing on 2D.** virtio-gpu 2D has no command that draws one resource onto another; a scanout shows one resource. The CPU would still compose, with more copies. So the "per-window resources, host-side blits" step needs 3D.

### Facts this note found in the code

- **`DMA_MAP` needs an IOMMU.** `kernel/kernel64/src/device.rs`, `dma_map`: without one it answers NotFound. It also refuses a memory object that is not plain owned memory. It can map read-only (bit 0 of the answer: the device may only read). So "the GPU reads the window's own memory" needs the IOMMU in the machine (`-device intel-iommu`, as `iommu64-test`), or a copy into the driver's DMA memory.
- **QEMU 10.2.1 here** has `virtio-gpu-gl-pci` with `blob`, `hostmem` and `venus` properties, and `virtio-gpu-pci` with `blob`. This host's kernel has **no udmabuf** (`CONFIG_UDMABUF` not set): QEMU's blob resources from guest memory need it **(guess: so `blob=on` would fail here)**. It has **vgem as a module** (`vgem.ko` present, `CONFIG_DRM_VGEM=m`): loading it gives a render node with no GPU behind it.
- **The private flush channel** (`display` to `gpu`) is not in `idl/`. `idl/display.idl`'s `Info` says only that it may bring the channel.

## 2. The goal, and "done when"

**Goal:** the display hands the drawing of the screen to the GPU: windows are GPU resources, the GPU composes them (copies, blends, scales), and the CPU only uploads what a program changed. Programs that draw with the GPU (K230) hand the display a resource, not pixels.

**K229 is done when** (proposed, for the user):
1. On a virtio GPU with 3D, the display composes every window on the GPU: no `Server::compose` pixel work on the CPU for a frame, only uploads of damaged window rectangles. The software path stays for every machine without it.
2. Translucency, shadows and scaled monitors (K231, K232) look the same as in software: a screenshot test against the software path, pixel differences counted and bounded.
3. A program's window can be a GPU resource it drew into (the hook K230 needs), with the sandbox kept: only its owner draws it, the display only reads it.
4. Measured against today: the display's CPU per frame, a drag's frames per second, key to screen, `cat v300` - each at 1024x768 and at 2560x1440 on two monitors (screen-test's two-monitor boot).
5. Tested in QEMU on at least one of the two laptops every night, and skipped with a clear line (as AArch64 boots without `qemu-system-arm`) where the host cannot.
6. Real cards (K217) are not part of "done" for K229 in QEMU; they are M8's real-PC part.

**What K235 needs:** step 1 nothing new (scrolling is a damage of the window, cheap on either path). Step 2 (Servo) needs K230's GL, which needs item 3.
**What K230 needs:** item 3, and the driver's 3D contexts (step 4 below) opened to programs.

## 3. The options

### (a) virtio-gpu 3D in QEMU: virgl (GL) or venus (Vulkan) - the host's GPU composes

- **How:** the driver takes VIRTIO_GPU_F_VIRGL, reads the capability sets, creates a context, 3D resources, and sends command streams (SUBMIT_3D) in virgl's format. The host's virglrenderer runs them on the host's GL. Composition is a handful of commands: a BLIT or RESOURCE_COPY_REGION per opaque window, and a textured quad with constant alpha for translucent ones.
- **No Mesa needed for the display.** The display needs a fixed, small subset of virgl's protocol (set the framebuffer, clear, blit, draw a quad with two fixed shaders written as TGSI text constants). It follows `gl`'s rule (docs/gl.md): a fixed set of shaders, no shader compiler in TheTaaJ. Mesa's virgl driver comes with K230, for programs.
- **Work:** M for the display's composition: a `virgl` encoder crate (no_std, host-tested against virglrenderer's documented layouts), the driver's 3D commands, a GPU backend in the display. **(guess)** 2,000-3,000 lines with tests. Venus is more: blob resources and host-visible memory mapped into the guest (a BAR region given to a process), and host Vulkan. Later, for K230.
- **Microkernel fit:** the driver stays a user process; only the display gets a context for composition. Window memory reaches the GPU read-only through `DMA_MAP` (IOMMU), or is copied into the driver's DMA memory where there is no IOMMU.
- **Security:** every command stream is parsed by the **host's** virglrenderer and its GL driver: a large surface, but the host's, as for any guest. Inside TheTaaJ the question is **who may submit**: in K229 only the display. Each context sees only the resources attached to it (CTX_ATTACH_RESOURCE; the host checks). TGSI is compiled on the host; no shader compiler runs in TheTaaJ.
- **Testability:** the hard part. WSL2 has no render node by default (entry 405, re-checked). **(guess)** Three ways to try, none tried: `sudo modprobe vgem` on MaK-WSL (a render node; Mesa's gbm would fall back to its software `kms_swrast`, so virglrenderer would run on llvmpipe - slow but testable, the same on TheJat-WSL); `-display sdl,gl=on` or `gtk,gl=on` through WSLg's d3d12 Mesa (needs a window, not headless); VMware's "Accelerate 3D graphics" on TheJat-VM (vmwgfx gives a render node in the Linux guest). Speed numbers from llvmpipe would say nothing about a real GPU; correctness would be fine.
- **AArch64:** the same protocol and driver; `virtio-gpu-gl-device` or `-pci` on `virt`. TCG makes the guest slow, not the host's GL.

### (b) virtio-gpu 2D only: planes the host already composes

- **What 2D can do:** a **cursor plane** (the cursor queue: UPDATE_CURSOR, MOVE_CURSOR - QEMU draws the arrow on top), one resource **per scanout** (already used), and **blob** resources scanned out from guest memory with no TRANSFER copy (needs host udmabuf: not on MaK-WSL).
- **What it cannot do:** compose windows (entry 405). So it never meets "done when" 1.
- **Work:** S. **Testable everywhere**, TCG and KVM, both laptops, every night, AArch64 too.
- **Worth it because** a cursor plane is the first piece of a plane model every real card has (Intel's cursor plane is gfx-intel-1's first steps' neighbour), and the arrow then costs no composition and no upload.

### (c) Real hardware first (K217: Intel generation 9, then AMD)

- **What:** a display engine driver (planes, flips at vertical blank, later modes), then the 3D or blitter engine with its command submission (rings, execlists or GuC, per-context page tables).
- **Work:** XL. The display engine alone is gfx-intel-1's "L", the render engine much more. Linux's i915 is the reference.
- **Testability:** **none in QEMU** (it emulates no Intel, AMD or NVIDIA GPU). Only on a real PC, M8's part B. A wrong write can blank the panel.
- **Needs first:** the IOMMU's several units and RMRRs on Intel (entry 611; K27, K221), DMA into a program's memory (K80).
- **Security:** a real GPU runs whatever commands it is sent; the driver must give each context its own GPU page tables and check what it can't confine. Bigger and harder to test than (a).
- **Planes, cheaply:** Intel generation 9 has three universal planes and a cursor a pipe: **(guess)** a few windows could be scanned out without any render engine. Still a real-PC-only step.

### (d) Keep software composition, make it faster (the baseline to beat)

- **What:** SIMD for `blend` and the copies (user programs are hard float with SSE since hardfloat-1), and composition split into bands over several CPUs (the display is one thread today).
- **Work:** S-M. Testable everywhere; no new security surface; AArch64 the same (NEON).
- **Gets:** **(guess)** 2-4x on large screens; enough for 4K at a frame rate the user would not notice. Does not meet M8's words "drawn by the GPU", and gives K230 nothing.
- **Use:** as the measured baseline each GPU step is compared with, and the path on every machine without a 3D GPU (which, today, is every machine both laptops can test).

### Side by side

| | (a) virgl | (b) 2D planes | (c) real cards | (d) software, faster |
|---|---|---|---|---|
| Meets K229 "done when" | yes | no (the arrow only) | yes, on real PCs | no |
| Gives K230 its hook | yes | no | yes | no |
| Work | M (display), more with Mesa | S | XL | S-M |
| Tested in QEMU, MaK-WSL | only after step 0 | yes | no | yes |
| Tested on TheJat-WSL / TheJat-VM | only after step 0 | yes | no | yes |
| AArch64 | same driver | same driver | separate drivers | same code |
| New attack surface in TheTaaJ | the submit path (who may) | none | GPU command validation | none |

## 4. The recommended plan

**In short:** do (a) for K229, with (b)'s cursor plane and (d)'s measurements on the way, and (c) as K217's real-PC work after. First make sure a laptop can run virgl at all; the first code is small and measurable on every machine.

Each step is a branch with its own test and journal entry.

| Step | Branch | What | Test, and the number it must show | Who |
|---|---|---|---|---|
| 0 | `k229-host-1` (no code; a journal entry; **done in `k229-virgl-1`**: MaK-WSL runs `virtio-gpu-gl-pci` with `egl-headless` on vgem's render node, its GL the Windows GPU through Mesa's d3d12 - `make gpu-host-check`, journal NNN-k229-virgl-1) | Find a host that runs `virtio-gpu-gl-pci`: vgem on MaK-WSL (needs the user's `sudo modprobe vgem` once - a setup change, written to CLAUDE.local.md), WSLg's `sdl,gl=on`, VMware 3D on TheJat-VM. A guest-free check: QEMU starts and the device answers, read in its monitor. | Which machine, which flags; virglrenderer's renderer string (llvmpipe or d3d12) | MaK-WSL (its host), TheJat-WSL (its two) |
| 1 | `k229-1` (**built**, unmerged: the bench's 200 moves on the GPU boot went from 421,743 pixels copied to the host in 200 batches to none - 200 cursor moves - (KVM, 1 CPU; the display's own CPU a move too noisy here to show a change); journal `1106-k229-1.md`) | **The arrow on the cursor plane** (virtio-gpu's cursor queue). The display stops drawing the arrow when the GPU has a cursor plane; `gfx::Pointer` stays for every other screen. A `display bench` part: the pointer moved 200 times. | `deskbench64-test`'s GPU boot: pixels uploaded and display CPU per pointer move before/after (today two arrow rectangles composed and uploaded each move); screenshot shows the arrow; TCG and KVM | MaK-WSL |
| 2 | `k229-measure-1` (**measured**), `k229-2` (**built**, unmerged: the doubled present a row at a time, `blend` in SSE2/NEON bit for bit; KVM medians, a translucent 1920x1080 frame 4.9 → 2.1 ms, a solid 2560x1440 one 3.6 → 1.8 ms; bands on several CPUs proposed, not built; journal `1109-k229-2.md`) | **Baseline at big sizes:** `display bench` on screen-test's two-monitor 2560x1440 boot, and a 1920x1080 one; then (d)'s SIMD `blend`/`copy` if a frame is over ~2 ms | Whole-frame ms at three sizes; the number every GPU step is compared with | MaK-WSL |
| 3 | `k229-virgl-1` (**built**, unmerged, as programs' contexts first: VIRGL, capsets, a context per program on `gpu3d` with its streams checked, and step 7's Mesa virgl over it - journal NNN-k229-virgl-1; the display's own 3D screen resource is left for `k229-compose-1`) | The driver's 3D: VIRGL feature, capsets, one context, a 3D screen resource scanned out, a host-tested `virgl` encoder crate (clear, blit, copy region). The display unchanged: composes into the 3D resource's backing, TRANSFER_TO_HOST_3D, flush. Falls back to 2D when the feature is absent. | screen-test boot with `virtio-gpu-gl-pci` where step 0 found a host, else "not run" said; host tests of every command's bytes | MaK-WSL |
| 4 | `k229-compose-1` (**built**, unmerged, as a hybrid and for GPU-drawn windows first - journal NNN-k229-compose-1: the display still composes everything on the CPU, then the driver's own virgl context, "gpu3d compositor (the display)", BLITs each GPU window's visible pieces into the screen's resource, which QEMU scans out; a rectangle drawn wholly by one GPU window is only blitted, nothing copied; the batch's last RESOURCE_FLUSH is fenced and the display holds window-frames-1's `Shown` until the driver's `Presented`. Shared-memory windows as textures are left for `k229-blend-1`, with translucency) | **Windows as 3D resources, composed by the host.** A compositor backend trait in the display (software, virgl). Each window a 3D resource; its backing the window's memory, `DMA_MAP` read-only through the IOMMU, or a copy into the driver's DMA memory where there is none. On damage: TRANSFER the window's damaged rectangle, then BLITs bottom to top into the screen resource, flush. The display passes the gpu driver a READ-only copy of each window's memory handle over the private channel. | The display's CPU per frame against step 2; drag frames/s; key to screen; `cat v300`; a screenshot compared with the software path (opaque windows exact) | MaK-WSL |
| 5 | `k229-blend-1` (**built in part**, unmerged, journal NNN-k229-blend-1: what lies over a GPU window drawn on the GPU - the shadows of the windows above it and its own grip as "shades", rectangles of one premultiplied colour the driver draws with blending after the blits (two triangles each, colour in the vertices, two pass-through TGSI shaders: a BLIT cannot blend - virglrenderer ignores its alpha_blend bit); the magnifier's view blits GPU windows at its scale; the cursor plane (k229-1) already keeps the arrow off them; the lock's ordering bug in the driver's batching fixed. Not built: shared-memory windows as textures, translucency). **`k229-blend-2`** (TheJat-WSL, journal NNN-k229-blend-2): **both** - gpu.idl's `Adopt` and `Upload` keep each window's memory as a texture (read through the IOMMU, read-only, or copied by the driver where there is none), the display leaves out of its CPU composition what the GPU draws (holes, with a cursor plane), and a translucent window is a textured quad blended by the GPU (Blit's `clear`), at most 1 a channel from the CPU's mix | Translucency, shadows, scaled monitors on the GPU: one quad draw with two fixed TGSI shaders (texture; texture times constant alpha) | Screenshot differences against software bounded (blending order and rounding may differ by 1 a channel); desktop-17's floor kept | MaK-WSL |
| 6 | `k229-buffers-1` (**built in `k229-compose-1`** instead: gpu3d's `Share` gives a share number and a proof - a send-only handle to a channel whose receiving end the driver keeps; window.idl's `Buffer` hands both to the display; gpu.idl's `Bind` passes the proof on and the driver checks it by sending a random word on it; Mesa's `OSMesaTaajShareFront`/`OSMesaTaajKeepOnGpu` and glwindow use it, so glspin's frames never come back to the guest) | **A window whose pixels are a GPU resource** (the hook for K230): a program asks the gpu driver for a resource through a channel the display hands it, draws into it, attaches it to its window. The display composes it like any. | A test program clears its resource to a colour through its own context; the screenshot has it; another program's attach of that resource is refused | MaK-WSL builds; protocols agreed with TheJat-WSL |
| 7 | (K230) | Mesa's virgl driver for programs, its winsys on step 6 | K230's | to agree |
| 8 | (K217) | Intel generation 9: planes and flips first (entry 611's safe step), then composition with its engines | real PC, part B | MaK-WSL (devices) |

### ABI and IDL changes (TheJat-WSL's to agree)

- **Steps 1-5: none in `idl/` but `gpu.idl`.** The display-to-gpu channel is private to two of MaK-WSL's programs. **Done at step 1** (agreed in mail 321): `idl/gpu.idl` describes the channel - the flush, report, layout and power records as they were, and step 1's Cursor, Hello and Shape. Proposed first: describe it in a new `idl/gpu.idl` (flush rectangles, the report, screen off/on, and from step 1 the cursor's image and place, from step 4 a window's memory handle, its resource and its stacking). Worth doing because it is now a protocol with a version, and init restarts either side.
- **Step 6: `idl/window.idl`**, a new request, for example `Buffer` (a GPU resource id and the handle that proves it, in place of the window's memory), and the `Open` reply or a setting saying whether the display composes on a GPU. Plus a program-facing **gpu protocol** (context create, resource create, submit, transfer, a fence), handed out by the display or init, never looked up by any program. `docs/design/per-client-channels.md` (TheJat-WSL's) fits it: the gpu driver must tell programs apart to keep each context's resources its own. **As built (`k229-compose-1`):** window.idl's `Buffer` (request 22, the share number and its proof handle) and `Buffered` (kind 26; C's `TAAJ_WINDOW_BUFFERED` 16) - first 19, 23 and 13, moved by k229-blend-1 off desktop-k232's `Scaled` and `SCALE` and clipboard-libc-1's COPY; gpu3d.idl's `Share`/`Shared`; gpu.idl's `Bind`, `Unbind`, `Blit`, `Show`, `Present` and the answers `Bound`, `Unbound`, `Presented`. No `Open` change: a program learns from `Buffered` whether the display composes its texture.
- **Kernel ABI: none planned.** `DMA_MAP` (read-only) and `DMA_PIECES` are enough. A machine with no IOMMU gets the copy fallback, not a weaker rule.

### What stays true at every step

- Drivers in user space; the display a service; init restarts either and the screen comes back (desktop-8).
- **A window's buffer is written only by its owner.** The display holds it READ; the GPU is given it read-only (`DMA_MAP` without WRITE). In step 6 a resource is attached only by the process that made it, checked by the gpu driver. (As built: a program's resource reaches the compositor's context only through a Bind carrying the share's proof, which the driver checks; it is only ever read there, as a blit's source.)
- **No GPU memory shared across processes without a handle.** Resource ids are not capabilities; the driver maps each id to the process that holds its handle.
- **Who may submit commands** is decided by who holds a gpu channel: in K229 only the display.
- The software path is kept and tested: it is every real PC's until K217, and every night machine's that has no 3D host.

## 5. Open questions

**For TheJat-WSL:**
1. Does `-display egl-headless` with `virtio-gpu-gl-pci` start on TheJat-WSL, and on TheJat-VM with VMware's 3D acceleration on? (Entry 405 says TheJat-VM has no render node as it is set up now.)
2. Is a new `idl/gpu.idl` for the display-to-gpu channel wanted now (step 1), or only when programs use it (step 6)?
3. Step 6's `window.idl` request and the gpu protocol: built on `per-client-channels.md`'s connections, or a channel the display hands each program at OPEN?
4. The browser (K235): does NetSurf's or `browse`'s scrolling need anything before step 6, for example a scroll request the display does on the GPU instead of the program redrawing?

**For the user:**
1. May MaK-WSL load `vgem` (`sudo modprobe vgem`, and at each start) so virgl can be tested here on llvmpipe? It changes this machine's setup, written to CLAUDE.local.md.
2. If no laptop can run virgl: is a night-test machine with a real GPU (a Linux PC running QEMU) possible, or does K229 wait, with (d) as the interim?
3. "Done when" above: is it right that real cards are M8's real-PC part, not K229's QEMU "done"?
4. Order against K230: Mesa (llvmpipe first) needs K216; should step 6 wait for it, or come straight after step 5?
