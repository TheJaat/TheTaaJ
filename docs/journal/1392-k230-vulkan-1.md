# k230-vulkan-1 (K230): Vulkan's first step - lavapipe needs run-time code, which TheTaaJ refuses by design (measured); vkspin written and run on Linux's lavapipe with no loader; the rest designed

*Journal entry · MaK-WSL, 2026-12-25. On `mesa-3` (a1b330332: mesa-1, mesa-2, malloc-large-1) with main merged in. TheTaaJ only (no kernel, libc or Makefile change): `ports/mesa/vkspin.c` (new), docs/gl.md, K230's row. Not booted: nothing in this step runs on TheTaaJ yet (Why).*

## Why

K230 is the user's "OpenGL, then Vulkan; a GPU for programs". mesa-1 to mesa-3 gave TheTaaJ OpenGL through Mesa's softpipe, in a window. The next step asked for was Vulkan: Mesa's **lavapipe** (Vulkan on the CPU) running on TheTaaJ, a demo `vkspin` drawing a lit cube offscreen and showing it in a window, and a boot test checking its first frame to the pixel against Linux's.

The first thing was to find out what lavapipe needs that TheTaaJ does not have. The answer stops the step short of running on TheTaaJ, and the stop is a decision for the user, not a gap to fill: **lavapipe compiles every shader into machine code while the program runs, and TheTaaJ lets no program make memory it can run.** That is measured below. What is sound without that decision is done: the demo, written to the design the port will use (no Vulkan loader), and run on Linux's lavapipe; and the design for the rest, ready to build once the user has decided.

## Measured: what lavapipe needs

1. **LLVM, with no way round it.** Mesa 25.0.7's own build, configured for TheTaaJ (mesa-1's cross file and options, `-Dvulkan-drivers=swrast`), stops:
   - with `-Dllvm=disabled`: `meson.build:1843:2: ERROR: Problem encountered: lavapipe requires LLVM and is enabled, but LLVM is disabled.`
   - with `-Dllvm=enabled`: it looks for an LLVM with the modules `bitwriter, engine, mcdisassembler, mcjit, core, executionengine, scalaropts, transformutils, instcombine, native` (and `lto` if there) - an LLVM for the target, found through `llvm-config`.
   - lavapipe is llvmpipe's: `lvp_private.h` includes llvmpipe's `lp_jit.h`, its descriptor sets are llvmpipe's JIT structures (`lvp_descriptor_set.c` includes `lp_texture.h`). There is no softpipe (interpreter) path to put under it, as OSMesa had.
2. **A JIT: code written into memory, then run.** llvmpipe compiles each shader, and its fixed stages (vertex fetch, triangle setup, the rasteriser's fragment loops), with LLVM's MCJIT (`gallivm/lp_bld_misc.cpp`): `llvm::SectionMemoryManager` takes memory with `mmap` (read and write), LLVM writes the code, then `sys::Memory::protectMappedMemory` makes it read and execute (`mprotect(PROT_READ | PROT_EXEC)`, ports/llvm's `Support/Unix/Memory.inc`). On TheTaaJ that call fails, by design, at three levels:
   - libc: `mmap` and `mprotect` refuse `PROT_EXEC` with EACCES (`libc/c/mmap.c`, `mprotect`'s first lines; sys/mman.h says why: "the kernel maps nothing both writable and executable, and code only from a program's own file"). clib checks the mmap half in every `boot64-test` ("mmap: no executable memory").
   - the kernel: `MEMORY_PROTECT`'s `access` has three values, none, read, read and write - "never run" (abi's `access`, kernel64's `protections.rs`). There is no number to ask for execute.
   - the one door for code into a running program is `PROCESS_MAP_IMAGE` (shlib-8): only an image **imaged** linked from a library on the system's library paths, checked whole before it is mapped. A shader compiled a moment ago is no such file.
   So llvmpipe built for TheTaaJ would fail at its first shader. This is the decision docs/gl.md and docs/browser.md left open ("the W^X question", "a decision on JIT memory"); it is the user's, and nothing here decides it.
3. **glslang on the build machine.** Mesa's Vulkan runtime compiles its own GLSL shaders (acceleration structures, radix sort, ASTC decoding) to SPIR-V while it builds, with `glslangValidator`: with LLVM said off, the same configuration first stops at `meson.build:648:15: ERROR: Program 'glslangValidator' not found or not executable`. lavapipe uses them (`lvp_acceleration_structure.c`). This machine has no glslang (and no password-less sudo to install Ubuntu's), and no port or host tool of TheTaaJ's builds it. A host tool like Meson and Mako for mesa-1: glslang's release source, pinned and checked, built for the host. Small, but not done here: it is worth doing only once (2) is decided.
4. **LLVM as a library for TheTaaJ: possible, not yet built.** `host-tools/llvm-23.1.5` is the host's LLVM (Linux's libraries; and it was built without ExecutionEngine, MCJIT or RuntimeDyld - `build-llvm-23.1.5/lib` has 122 archives, none of them), so it cannot be linked into a TheTaaJ program. TheTaaJ's own LLVM is `ports/llvm`, built by `tools/build-llvm.py`, whose `lib:NAME` mode archives a library and those it needs without linking a tool - rustc's LLVM (J21) is built so and linked into rustc on TheTaaJ. The port has `lib/ExecutionEngine` (MCJIT, RuntimeDyld, Orc, JITLink). Not measured: whether ExecutionEngine compiles for TheTaaJ (it was never asked for), and its size in a program. Mesa would find it through a small `llvm-config` that build-mesa.sh writes (Meson's config-tool method), as the cross file stands in for a compiler.

## Design

### The JIT door (for the user to decide)

The choices, each keeping TheTaaJ's rule that no page is ever writable and executable at once:

| | A. One-way code pages, behind a handle | B. Two mappings of one memory object | C. Shaders linked by imaged |
|---|---|---|---|
| What | A program holding a **JIT handle** may turn pages of its reserved memory from read-write to read-execute; a page made code never becomes writable again (only discarded or unmapped) | The same memory mapped writable at one address, executable at another | The program hands its compiled code to imaged, which links it into an image the kernel maps |
| W^X | Per page, at every moment | Per mapping only: a write through the other address changes running code | Kept |
| Who may | Programs init gives the handle (their manifest says so), as the linker handle is given to imaged only; any other program gets EACCES as today | The same handle | Any program imaged serves - so "code only from files imaged checked" would mean nothing |
| LLVM, Mesa | Unchanged: SectionMemoryManager's allocate, write, protect | A memory manager of TheTaaJ's | A memory manager that talks to imaged; a round trip and a map per shader (llvmpipe compiles many small functions, one per draw state) |
| Kernel | `access::READ_EXECUTE`, refused without the handle; READ_WRITE refused on a page that has been code; the I-cache made right on AArch64 at the change (`__clear_cache` stays empty: the kernel's job) | A new mapping kind | None new |

**Recommended: A.** It is what OpenBSD's and PaX's MPROTECT models are (W^X per page, no going back), behind a capability so that the rule "code only from files" stays true for every program not given the handle - a shell, a service, a ported command-line tool. B is weaker (the alias is the hole JIT spraying uses). C keeps the words of the rule and loses its meaning. With A, llvmpipe (GL) and lavapipe (Vulkan) run as on Linux, and the browser's JavaScript JIT (docs/browser.md) uses the same door. The ask for the user: may programs that ask in their manifest get a JIT handle, and should it be on by default for any program linked with Mesa?

### Vulkan without a loader

Vulkan programs on Linux link `libvulkan.so`, Khronos's loader: it reads the drivers' JSON manifests, `dlopen`s each driver (an ICD), puts layers (validation, overlays) between the program and the driver, and joins several GPUs into one list. **On TheTaaJ, at first, there is none: the driver is linked into the program, and the program takes every function from the driver's own `vk_icdGetInstanceProcAddr`**, the entry point every ICD exports for the loader (after `vk_icdNegotiateLoaderICDInterfaceVersion`, which the loader always calls first).
- Why: TheTaaJ's programs are static, and `dlopen` loads only what imaged links from the system's library paths. With one driver (lavapipe) there is nothing to choose between; the loader's work is all for many drivers and layers.
- What it costs: no validation layers on TheTaaJ (they run on Linux, where vkspin is tested first); a program written against the loader's exported `vkCreateInstance` and the rest needs them as pointers (`VK_NO_PROTOTYPES` and a table - what volk does, and what most engines do anyway).
- What changes for lavapipe: its target is a `shared_library` (`src/gallium/targets/lavapipe/meson.build`); a patch makes it a static `library`, as 01-osmesa-static.patch does for OSMesa.
- Dispatchable handles still start with the loader's slot, set to `ICD_LOADER_MAGIC` by Mesa (`vk_object.c`); a loader would put its table there. With none, nothing reads it, and the driver's entry points take its handles as they are.
- When a second driver comes (venus over virtio-gpu, then a real card): a small static loader in libc's place (one table per linked driver, chosen at `vkCreateInstance`) - or Khronos's loader, once K216's libraries can carry drivers.

### vkspin

`ports/mesa/vkspin.c`, glspin's cube through Vulkan 1.0:
- **Offscreen:** a B8G8R8A8_UNORM colour image and a D16_UNORM depth image, one render pass (cleared to glspin's colour, so the boot test can find the window as glspin-check.py does), a pipeline whose viewport and scissor are set as each frame is recorded (a resize makes new images, not a new pipeline), the cube's vertices and indices in one buffer, two 4x4 matrices as push constants. The finished picture is copied into a buffer the program reads (`vkCmdCopyImageToBuffer`, then a barrier to the host's reads), waited for with a fence.
- **In a window (TheTaaJ):** each frame copied from that buffer into the window's pixels, a plain copy of rows where the screen is 8 bits a channel with blue lowest (QEMU's), converted otherwise, the window damaged, frames paced to the display's tick - glwindow.c's rules, without OSMesa. One copy a frame more than glspin's (the image to the buffer, then to the window) until a driver can draw into memory the window shares.
- **The shaders are SPIR-V written by the program** (`spirv_vertex`, `spirv_fragment`, each with its GLSL beside it): there is no GLSL-to-SPIR-V compiler on either build machine (above, 3), and 70 instructions written out are clearer to review than a blob of words made by a tool one machine has. The vertex shader lights per vertex: `colour * (0.25 + 0.8 * max(dot(n, light), 0))`, the light glspin's direction in eye space.
- **The first frame is the same bits on every machine:** glspin's fixed first turn (no sinf or cosf), its matrices multiplied with fused multiply-adds off (`#pragma STDC FP_CONTRACT OFF`), the light's direction written as constants. The rasteriser's own results are then the driver's: lavapipe's on TheTaaJ must be compared with **the same Mesa and LLVM** on Linux (a `make vulkan-host` beside `mesa-host`), not with the host's installed lavapipe (Tests).
- `--headless [--frames N] [FILE.ppm]`, `--still`, `--frames N`, `--size WxH`, and its lines (`[vkspin] ...`, through syslog on TheTaaJ), as glspin's.

## Bugs

1. **vkspin's first version culled the faces in front and drew the cube's inside.**
   - Evidence: the first frame (PPM made a PNG and looked at) showed three dim inner faces - green, cyan, a yellow floor - where glspin shows red, blue and purple outer ones. Drawn again with culling off (`VK_CULL_MODE_NONE`), the outer faces showed, and 4 pixels on the silhouette differed from the same picture drawn with `VK_FRONT_FACE_COUNTER_CLOCKWISE` (back-face fragments winning ties in a 16-bit depth buffer: what culling exists to avoid).
   - Cause: its comment's reasoning - "the projection turns y down, so in the framebuffer's coordinates the faces wind clockwise" - double-counted the flip. The flip keeps the picture upright, so the faces still wind counter-clockwise on the screen, and Vulkan's facing formula has its own minus sign for the framebuffer's y down: COUNTER_CLOCKWISE is right.
   - Fix: `VK_FRONT_FACE_COUNTER_CLOCKWISE`, its comment rewritten to say why.
   - Proof: the picture shows the outer faces, lit as glspin's, and its bytes are the same as with COUNTER_CLOCKWISE built separately (`cmp`): hash `09b4196535156c61`.
2. **`#include <vulkan/vulkan.h>` declares every Vulkan function** (twenty "redefinition of 'vkCreateInstance' as different kind of symbol" errors).
   - Cause: the header declares the loader's exported functions unless told not to, and vkspin names its pointers the same.
   - Fix: `VK_NO_PROTOTYPES`, with a comment: with no loader there is no library to link those names from.
   - Proof: vkspin compiles with `-std=c11 -Wall -Wextra -Werror` (Tests).

## Tests

Only what was run, all on MaK-WSL, 2026-12-25:
- **Mesa's configuration, for TheTaaJ** (Meson only, mesa-1's cross file and options with `-Dvulkan-drivers=swrast`, in a scratch directory, nothing built): the three stops quoted in Measured (glslangValidator; LLVM disabled; no LLVM for the target).
- **vkspin on Linux, on the host's lavapipe with no loader:** built `clang -O2 -std=c11 -Wall -Wextra -Werror` (Ubuntu's clang 21) against Mesa 25.0.7's Vulkan headers and linked with `/usr/lib/x86_64-linux-gnu/libvulkan_lvp.so` (Ubuntu's Mesa 26.0.8, LLVM 21.1.8) - the driver's `vk_icdGetInstanceProcAddr` the only way in:
  ```
  [vkspin] llvmpipe (LLVM 21.1.8, 256 bits), Vulkan 1.4.335
  [vkspin] headless 640x480: first frame hash 09b4196535156c61
  [vkspin] headless: device and pipeline 16586 us, first frame 11043 us; 100 frames, 640x480: 1132 us a frame (883 a second)
  [vkspin] ok
  ```
  - Three runs: the same hash each time; 1132-1271 us a frame (glspin on softpipe, the same machine: 3.5-5 ms, mesa-3).
  - The picture looked at (made a PNG): the cube's outer faces, lit, on glspin's clear colour.
  - Under AddressSanitizer and UBSan (LLVM 18.1.3's clang, leaks not checked: LLVM's own allocations at exit), 5 frames: no report, the same hash.
  - The hash is not a reference for TheTaaJ: it is Mesa 26.0.8's and LLVM 21's (Design).
- **vkspin compiled for TheTaaJ** (LLVM 23.1.5's clang, `--target=x86_64-unknown-none-elf` and `aarch64-unknown-none-elf`, TheTaaJ's libc headers, `-D__TAAJ__ -std=c11 -O2 -Wall -Wextra -Werror -fPIE -fstack-protector-strong`): both compile; the object's undefined symbols are libc's, taaj/window.h's, and the driver's two, `vk_icdGetInstanceProcAddr` and `vk_icdNegotiateLoaderICDInterfaceVersion`. Not linked: there is no lavapipe for TheTaaJ.
- **Not run:** no boot (there is nothing new to run on TheTaaJ), no `make user64` (no program of TheTaaJ's changed), no `mesa64-test` (nothing Mesa's build makes changed: vkspin.c is not built by build-mesa.sh yet).

## What is next

1. **The user's decision on the JIT door** (Design; recommended A). Without it, neither llvmpipe nor lavapipe can run on TheTaaJ.
2. Then, in order: the kernel's `READ_EXECUTE` behind the JIT handle, and libc's `mprotect` passing `PROT_EXEC` to it; LLVM's ExecutionEngine built for TheTaaJ by build-llvm.py's `lib:` mode, and an `llvm-config` for Mesa's build; glslang for the host, pinned; **llvmpipe** for GL first (glspin and osmesa-test on it: the same programs, faster - softpipe stays the fallback); then lavapipe, statically linked (a patch to its target), vkspin built by build-mesa.sh, `make vulkan-host` (the same Mesa and LLVM on Linux, for the reference hash), and `vulkan64-test` by mesa64-test's rules (`TEST64_MESA=auto`).
3. Later: venus (Vulkan over virtio-gpu) and the small static loader.

## The goals

- Safe: nothing here weakens W^X; the step stops where it would have to, and says what the choice is.
- Portable: vkspin is plain Vulkan 1.0 with no loader, the same file on Linux and TheTaaJ; the port is Mesa's own lavapipe.
- Modular: the driver runs inside the program; the window sees only finished pixels, as with glspin.
- Fast: lavapipe on Linux draws vkspin's frame in about 1.2 ms against softpipe's 3.5-5 ms for glspin: what the JIT decision buys.

## Testing note

Nothing of this step runs on TheTaaJ yet: lavapipe needs run-time code, which waits on the user's decision (the entry's Design). vkspin can be tried on Linux, where the host has Mesa's lavapipe (`libvulkan_lvp.so`, Ubuntu's `mesa-vulkan-drivers`) and Vulkan's headers (Mesa's tree has them, `include/`, once `make mesa64` or `make mesa-host` has unpacked it):

```
clang -O2 -std=c11 -Wall -Wextra -Werror -Ibuild/mesa/x86_64/mesa-25.0.7/include ports/mesa/vkspin.c \
    -o /tmp/vkspin /usr/lib/x86_64-linux-gnu/libvulkan_lvp.so -lm
/tmp/vkspin --headless --frames 100 /tmp/vkspin.ppm
```

It should say the device (`llvmpipe (LLVM ...)`), `headless 640x480: first frame hash ...`, a frame time, and `ok`; /tmp/vkspin.ppm is a lit cube, red, blue and purple faces toward the viewer, on a dark blue ground. The hash depends on the host's Mesa and LLVM (`09b4196535156c61` with Ubuntu 26.04's Mesa 26.0.8 and LLVM 21.1.8) and is not checked.
