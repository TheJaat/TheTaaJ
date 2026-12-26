# 3-D graphics for TheTaaJ (K230): the software rasteriser, and the paths to a GPU

Written 2026-12-09 (gl-1), with the first code: the `gl` crate and its
demo, `gldemo`. K230 is the user's item "OpenGL, then Vulkan; a GPU for
programs". This note says what is there, and the order of what comes
after it, by the system's goals: fast, efficient, portable, extensible,
modular, safe, reliable.

## What is there (gl-1)

`gl/` is a software rasteriser with OpenGL ES 2's model and a fixed set
of shaders:

| GL ES 2 | `gl` |
|---|---|
| `glDrawArrays`, `glDrawElements` (triangles, strips, fans) | `Context::draw(shader, uniforms, primitive, vertices, indices)` |
| vertex attributes | `Vertex { position, colour, uv, normal }` |
| a program and its uniforms | `Shader::{Colour, Texture, TextureColour, Lit}`, `Uniforms` |
| `glEnable(GL_DEPTH_TEST)`, `glDepthFunc`, `glDepthMask` | `Context::depth_test`, `depth_write` |
| `glBlendFunc` (the common pairs) | `Blend::{Off, Alpha, Premultiplied, Add}` |
| `glCullFace`, `glViewport`, `glScissor`, `glClear` | `cull`, `viewport`, `scissor`, `clear` |
| `glTexImage2D`, `GL_NEAREST`/`GL_LINEAR`, `GL_REPEAT`/`GL_CLAMP_TO_EDGE` | `Texture`, `Filter`, `Wrap` |

Inside, the pipeline a GPU has: the vertex stage, clipping to the near
and far planes (the sides by a guard band: the rasteriser keeps to the
viewport), the divide by w, edge-function rasterising with the top-left
rule (an edge two triangles share is drawn once - a host test adds two
half-bright triangles and finds no pixel drawn twice), perspective-
correct varyings, the depth test, blending. It is `no_std` with no
machine in it: `cargo test` checks it against reference images
(`gl/tests/reference/*.ppm`, `GL_BLESS=1` to write them again after a
change meant to alter what is drawn - looked at first) and the
properties above. `gldemo` draws a lit, textured cube into a window;
`gui64-test` runs it for 120 frames and prints its speed.

**Why a fixed set of shaders, not GLSL:** a GLSL compiler is the
largest part of a GL implementation, and it is Mesa's. The fixed set
draws what TheTaaJ's own programs need (3-D views, textured quads for a
compositor's effects, sprites), with no compiler in the process.

## Programs and GL ES 2's API (gl-2)

- **`gl::program::Program`:** a vertex and a fragment shader written in
  Rust (the fragment may `discard`), with their attributes' and
  uniforms' names. `Context::draw_program` is the one pipeline; gl-1's
  fixed shaders are a program too.
- **`gl::es2::Gl`:** GL ES 2's calls one method each - buffers, attribute
  arrays, textures and units, programs, uniforms by location, the enable
  bits, glBlendFunc's factors, the viewport and scissor from the bottom
  left, `glGetError` - so code written to GL ES 2 moves here call for
  call, its shader sources swapped for a `Program`.
- **`gldemo scene`** (`gl::scene`): per-pixel lighting, a texture, a
  cut-out (discard) and a blended glass cube, through `es2` only.

**Why Rust programs, not an interpreter of a GLSL subset:** the
fragment shader runs once a pixel, and on a CPU it is most of a frame.
Compiled with the program, it is inlined into the rasteriser's loop; an
interpreter would decode it again for every pixel, ten to fifty times
slower. No shader parser sits in the process, and nothing is thrown
away: real GLSL comes with Mesa, next. Not a subset that is neither
GLSL nor fast.

## Mesa's softpipe behind OSMesa (mesa-1)

The user's decision of 2026-12-24: port Mesa, its software renderer
first. mesa-1 builds **Mesa 25.0.7** for TheTaaJ (`make mesa64`,
`ports/mesa`, `tools/build-mesa.sh`): gallium's **softpipe** (Mesa's
renderer with no JIT), Mesa's desktop-GL front end, the GLSL compiler
and NIR, behind **OSMesa** - a program draws with real OpenGL into
memory of its own, no window system needed. All static, by Mesa's own
Meson build with a cross file for TheTaaJ. Its first program,
`osmesa-test`, draws a triangle and checks its pixels against the
picture the same Mesa draws on Linux (`make mesa-host`).

**It runs on TheTaaJ (mesa-2):** `make mesa64-test` and `make
aarch64-mesa-test` boot osmesa-test, and its picture is the host's to
the bit on both x86_64 and AArch64 (`make mesa-aarch64`). A 64x64
frame takes as long as on Linux (37 against ~40 us under KVM); making
a context takes five times as long (~75 against ~14.5 ms), likely
TheTaaJ's malloc for blocks over 8 KiB - mesa-2's journal entry has
the numbers. test64 runs the two boots only where Mesa is built
(`TEST64_MESA=auto`): its first build is long, the boot is not.

**GL in a window (mesa-3):** `ports/mesa/glwindow.c` (`glwindow.h`,
`libglwindow.a` beside libOSMesa.a) lets a C program draw with OSMesa
into a TheTaaJ window (libc's `taaj/window.h`) and present frames:
`taaj_glwindow_open`, `_present`, `_event`, `_until_frame`. OSMesa
always draws into softpipe's own texture and copies the finished
picture into the program's buffer at glFinish; the window's pixels
*are* that buffer when the screen is 8 bits a channel (XRGB8888, BGRA
in memory - QEMU's screens), so there is one copy per frame, Mesa's
own, and never a half-drawn frame in the window. Any other screen
format gets a buffer of the library's, converted at each present. The
library answers RESIZE (new pixels, the context put on them,
glViewport) and REDRAW itself, and paces frames to the display's: each
present asks the display to say when the frame is on the screen (the
window protocol's frame request, window-frames-1), and the next frame
is drawn when it has said - at most once a tick (100 a second), the
display's rate, and never a frame drawn over unseen. (mesa-3 paced by
a frame clock of one tick instead; libc keeps it for a display that
does not answer.) Its demo is
**`glspin`**, a lit, turning cube through the compatibility profile's
vertex arrays and fixed-function lighting; `mesa64-test` (and
`aarch64-mesa-test`) runs it, checks its first frame's every pixel on
the screen against the same Mesa's on Linux (AArch64's own: one pixel
differs there, likely fused multiply-adds), resizes it and closes it
by the window manager's keys. At 640x480 under KVM it draws a frame in
4-5 ms (about 200-250 a second; Linux: 3.5-5 ms) and shows 100 a second,
the display's rate (mesa-3's journal entry). `make run64` puts it on
the run disk where Mesa is built.

Which programs use which:

- **`gl` (ours, Rust):** TheTaaJ's own programs and services - `gldemo`,
  a compositor's effects - shaders written in Rust and compiled in, no
  GLSL compiler in the process; small and fast.
- **Mesa:** ported C and C++ programs written to OpenGL - real GLSL,
  every GL version softpipe offers (desktop GL 4.x's API in software).
  Large (osmesa-test is 13 MB), and slower than `gl` per pixel until
  llvmpipe (below).

Why 25.0.7 and OSMesa: 25.0 is the last Mesa with OSMesa, the shortest
way to a first picture. The next step moves to a current release and
an **EGL platform for TheTaaJ** - Mesa's EGL drawing into a window's
pixels, as its X11 and Wayland software paths do (a "sw winsys"
presenting into the display service's window buffer) - which is what
programs written to EGL (or SDL, GLFW over it) need. glwindow (mesa-3)
is the same idea over OSMesa, for TheTaaJ's own C programs now, and
what the EGL platform's present will do: draw into the window's
pixels, damage, and wait for the display's answer (swap interval 1).

## The paths after it, in order

### 1. Mesa's llvmpipe: real OpenGL for ported programs

**It runs (k230-llvmpipe-1, 2026-12-25).** On the PC, `make mesa64
MESA_LLVM=yes` (or plain `make mesa64` once LLVM's JIT and glslang are
built: MESA_LLVM=auto) builds Mesa with llvmpipe beside softpipe,
LLVM's JIT for TheTaaJ (`make llvm-jit64`: MCJIT, ORC and the X86 code
generator, built by build-llvm.py's `lib:` mode) linked into each
program. A program whose
manifest says `uses jit` (glspin, vkspin, llvmjit) draws with llvmpipe:
LLVM writes each shader's code into read-write pages and libc's
`mprotect(PROT_READ|PROT_EXEC)` turns them read-and-run through the
kernel's jit handle (jit-1, the user's option A - one way, never W+X).
Any other program is told (`gallivm: no jit handle ...`) and gets
softpipe; `glspin --driver softpipe` asks for it. `make
llvmpipe64-test` boots llvmjit (LLVM alone, and W^X on its code),
osmesa-test (no handle: softpipe), glspin on both drivers and vkspin on
lavapipe. The numbers are in k230-llvmpipe-1's journal entry.

Mesa is the open-source OpenGL (and GL ES, and Vulkan) of Linux and
the BSDs. Its **llvmpipe** driver runs on the CPU - shaders compiled to
machine code by LLVM, run on every core - and is what a port needs:
GLSL, every GL version to 4.5, the C API programs call.
- It needed: threads (there), a way to put LLVM's code into executable
  memory - decided (the jit handle, jit-1) and built - and LLVM for
  TheTaaJ as a library (llvm-jit64). Still static: each program carries
  LLVM (glspin is about 50 MB); K216's shared libraries would
  let them share one.
- The window system: Mesa's "kms_swrast"/"swrast" draws into memory a
  small EGL platform gives it - TheTaaJ's is the window's pixels (the
  same as `gl::Target::copy_to` today).
- TheTaaJ already builds LLVM itself (`ports/llvm`), so llvmpipe's JIT
  is LLVM the system has.

### 2. The GPU: virtio-gpu's 3-D modes, then real cards

- **virgl** (OpenGL over virtio-gpu): the guest's Mesa (the `virgl`
  driver) sends Gallium commands; the host's virglrenderer runs them on
  the host's GPU. QEMU has it (`-device virtio-gpu-gl`). TheTaaJ's
  `gpu` driver (K123, K232) speaks virtio-gpu's 2-D commands today; the
  3-D ones (CTX_CREATE, SUBMIT_3D, RESOURCE_CREATE_3D) are the same
  queue. The driver passes command buffers from a program's process to
  the device - it checks their resources are the program's, never their
  contents (the host checks those).
- **Built (k229-virgl-1, journal NNN-k229-virgl-1):** the `gpu` driver
  takes VIRGL when QEMU offers it (`virtio-gpu-gl-pci`) and serves
  programs their own 3D contexts on "gpu3d" (`idl/gpu3d.idl`;
  `taaj::gpu3d`, C's `taaj/gpu3d.h`). Mesa's virgl driver is built into
  TheTaaJ's OSMesa with a winsys of TheTaaJ's own over that channel
  (`ports/mesa/patches/05-virgl-taaj.patch`): an OSMesa program given
  "gpu3d" by its manifest (glspin) draws on the host's GPU, any other
  on softpipe, unchanged; `GALLIUM_DRIVER=softpipe` chooses the CPU
  anyway. The driver checks every command stream on its own copy -
  known commands only, only the program's resources - and makes the
  transfers itself (the journal's Security). On MaK-WSL the host's GL
  is the Windows GPU through Mesa's d3d12 (`make gpu-host-check`).
  Run with `make virgl64-test` (skipped where the host has no
  `virtio-gpu-gl`; `TAAJ_GPU=yes|no` forces it) and `make run64
  TAAJ_GPU=yes`.
- **Built (k229-compose-1, journal NNN-k229-compose-1):** a window's
  frames stay on the GPU. glwindow, drawing with virgl, shares OSMesa's
  colour texture with the display after its first frame
  (`OSMesaTaajShareFront`, patch 06; `taaj_gpu3d_share` and
  `taaj_window_buffer` underneath) and, once the display answers that it
  composes the window from it, stops copying each frame back
  (`OSMesaTaajKeepOnGpu`; `taaj_glwindow_on_gpu` says so). The GPU
  driver blits the texture into the screen on the host. glspin's frame
  went from about 6 ms (drawn, then copied back) to under 1 ms.
  `TAAJ_GLWINDOW_READBACK=1` keeps the copy, to compare.
- **Built (k229-blend-1, journal NNN-k229-blend-1):** such a window
  looks as one in memory does: the shadows of the windows above it and
  its resize grip are drawn over it on the GPU (blended rectangles in
  the driver's own context), the magnifier shows it at its scale, and
  the system's screens (the lock's) cover it whole.
- **venus** (Vulkan over virtio-gpu): the same, for Vulkan; newer, and
  what QEMU's and crosvm's GPU sharing is moving to.
- **Real GPUs** (Intel, AMD): a driver per family, each the size of a
  kernel's worth of code on Linux. Later, and a decision of its own.

### 3. Vulkan

Through Mesa as well: **lavapipe** (Vulkan on the CPU, llvmpipe's
cousin), then venus over virtio-gpu, then a real card's driver. Vulkan
is the API a modern browser engine (WebRender, docs/browser.md step 2)
and games use; OpenGL is kept beside it (Mesa's **Zink** runs GL over
Vulkan).

**What lavapipe needs, measured (k230-vulkan-1, 2026-12-25):**

- **LLVM, and a JIT.** Mesa's build refuses lavapipe without LLVM
  ("lavapipe requires LLVM"), and lavapipe is built on llvmpipe's JIT
  structures - there is no softpipe path under it. llvmpipe writes each
  shader's machine code into memory and then makes it executable
  (`mprotect(PROT_READ | PROT_EXEC)` from LLVM's SectionMemoryManager).
  TheTaaJ refuses that by design: libc's mmap and mprotect say EACCES,
  the kernel's MEMORY_PROTECT has no execute access, and the only way
  for code into a running program is an image imaged linked from the
  system's libraries. The user decided the JIT door (A: one-way
  read-execute pages for programs given a jit handle, jit-1), and
  k230-llvmpipe-1 built the rest:
- **glslang on the build machine:** `make host-glslang`, glslang 16.7.0
  pinned by its source's SHA-256 (tools/build-host-glslang.sh).
- **LLVM for TheTaaJ as a library:** `make llvm-jit64`, with an
  `llvm-config` build-mesa.sh writes for Mesa's Meson.
- **lavapipe static** (06-lavapipe-static.patch), vkspin linked to it
  and run in llvmpipe64-test. Not yet: `make vulkan-host` (the same
  Mesa and LLVM on Linux, for a reference picture: the host's LLVM has
  no ExecutionEngine), and AArch64.

**No Vulkan loader, at first.** The driver is linked into the program,
and the program takes every function from the driver's own
`vk_icdGetInstanceProcAddr` (`VK_NO_PROTOTYPES` and a table of
pointers): TheTaaJ's programs are static, and with one driver the
loader has nothing to choose. A small static loader comes with a second
driver (venus, a real card).

**`vkspin`** (`ports/mesa/vkspin.c`), glspin's cube through Vulkan 1.0:
drawn offscreen, copied into memory the program reads, then into a
window's pixels on TheTaaJ; its SPIR-V written by the program itself
(no GLSL compiler for Vulkan on the build machines). It runs on Linux
on the host's lavapipe with no loader (about 1.2 ms a 640x480 frame,
softpipe's glspin 3.5-5 ms); on TheTaaJ it runs on lavapipe
(k230-llvmpipe-1).

## How it fits the microkernel

- **A program draws into its own memory:** `gl` (and later Mesa's
  software drivers) run inside the program's process; the window server
  sees only finished pixels, as it does today. Nothing new crosses a
  process boundary.
- **A GPU is a device like any other:** its driver is a process with
  the device's registers and its DMA memory (K232 gave a display
  controller its screens in pieces); programs reach it only through a
  channel the window server or init hands them - a program with no
  such channel cannot touch the GPU.
- **Command buffers are checked for what they name, not what they
  draw:** the driver checks every resource a program's commands use is
  one the program made; the device (or the host's virglrenderer) checks
  the commands themselves, as it must for any guest.

## Measures

- `gldemo`: microseconds a frame for the cube at 320x240 (in
  `gui64-test`'s output; K230's journal entry has KVM's and TCG's).
- `gldemo scene` (gl-2): the scene's milliseconds a frame (gui64-test's
  output); on the host, `cargo run --release --example frame_cost
  scene` (gl-2's journal entry: 5.3 ms at 320x240, 70 ns a fragment;
  in TheTaaJ 123 ms while programs were soft float, **6.1 ms** since
  hardfloat-1 built them hard float - the host's speed).
- `glspin` (mesa-3), Mesa's softpipe in a window: microseconds a
  frame drawn at 640x480 and frames a second shown (mesa64-test's last
  line); `glspin --headless --frames 50` the same without a window, on
  Linux too (`make mesa-host` runs it).
- `virglcheck` (k229-virgl-1): a 1024x768 clear on the host's GPU and
  its picture copied back, 200 times (median, least, the submit alone);
  `glspin --headless --frames 200` under virgl against softpipe, and
  `--compare`'s count of differing pixels (virgl64-test's last lines).
- llvmpipe (k230-llvmpipe-1): llvmpipe64-test's last lines - glspin's
  microseconds a frame on softpipe and on llvmpipe in one boot, the
  speed-up, and vkspin's on lavapipe.
- Next: glmark2's scores against Linux's llvmpipe on the same machine.
