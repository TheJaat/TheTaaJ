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
programs that open a window need.

## The paths after it, in order

### 1. Mesa's llvmpipe: real OpenGL for ported programs

Mesa is the open-source OpenGL (and GL ES, and Vulkan) of Linux and
the BSDs. Its **llvmpipe** driver runs on the CPU - shaders compiled to
machine code by LLVM, run on every core - and is what a port needs:
GLSL, every GL version to 4.5, the C API programs call.
- It needs: K216 (shared libraries - libGL and LLVM are large; static is
  possible but each program would carry LLVM), threads (there), and a
  way to put LLVM's code into executable memory: the same W^X question
  as a JavaScript JIT (docs/browser.md). Until that is decided,
  **softpipe** (Mesa's interpreter, no JIT) runs the same programs,
  slower.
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
- Next, when llvmpipe runs: the same scene in both, and glmark2's
  scores against Linux's llvmpipe on the same machine.
