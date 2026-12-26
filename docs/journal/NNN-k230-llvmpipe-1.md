# k230-llvmpipe-1 (K230): llvmpipe on TheTaaJ - LLVM's JIT built for TheTaaJ behind the jit handle, Mesa's llvmpipe the GL driver of programs that ask for it (softpipe for the others), lavapipe static with vkspin; glslang a pinned host tool

*Journal entry · TheJat-WSL, 2026-12-25. On MaK-WSL's `k230-vulkan-1` (fa4b833ce: mesa-1 to mesa-3, the design, vkspin) with `jit-1` (ba414cf72, the jit handle; TheKernel 5cd53ded) and main merged in. TheTaaJ: `tools/build-llvm.py` (LLVM_NATIVE_TARGET), `ports/llvm/llvm/lib/Support/Unix/DynamicLibrary.inc` (this program's symbols on TheTaaJ), `ports/llvm/taaj/llvmjit.cpp` (new), `tools/build-mesa.sh` (LLVM_JIT: llvm-config, llvmpipe, lavapipe, vkspin), `ports/mesa/patches/05-llvmpipe-jit.patch` and `06-lavapipe-static.patch` (new), `ports/mesa/glspin.c` (`--driver`, its renderer said), `ports/mesa/vkspin.c` (its comment), `ports/mesa/llvmpipe-test.sh`, `glspin-check-test.py` (new), `glspin-check.py` (`near`), `mesa-test.sh` (glspin on softpipe), `tools/build-host-glslang.sh`, `tools/set-stack.py` (new), the manifests (glspin, llvmjit, vkspin) and servicefile's list of who may make code, the Makefile (llvm-jit64, llvmjit64, llvmpipe64-test, host-glslang, mesa64 with LLVM). TheKernel: none (jit-1's, merged).*

## Step 0: what was there

- K230's row (era-19): Mesa's softpipe behind OSMesa (mesa-1, mesa-2), GL in a window (mesa-3), and k230-vulkan-1: Vulkan's first step stopped at the JIT door, its design set out (A recommended). Handed over by MaK-WSL (mail 583): step 2 to TheJat-WSL, claimed as k230-llvmpipe-1.
- The JIT door is decided: the user chose A on 2026-12-25 and `jit-1` (TheJat-WSL, unmerged, ba414cf72 / TheKernel 5cd53ded) built it: init serves the kernel's jit handle as "jit", the shell gives it only to a manifest saying `uses jit`, libc's mmap/mprotect pass PROT_EXEC to MEMORY_PROTECT's READ_EXECUTE only with it, one way, never W+X. Its API for K230: "LLVM's SectionMemoryManager as it is".
- Branches: `git branch -r | grep -i -E 'k230|jit|llvm|glslang|vulkan|lavapipe|llvmpipe'`: origin/k230-vulkan-1 and origin/jit-1 (both unmerged: the base of this one), ports-32-jit-1 (jit-1's 32-bit arms: not needed here), llvm-23 and llvm-manifests-1 (merged). No llvmpipe, lavapipe or glslang branch.
- k230-vulkan-1's measured gaps, each taken here: (1) LLVM as a library for TheTaaJ with ExecutionEngine - never asked of build-llvm.py; TheTaaJ-fix10's lldb tree has LLVMExecutionEngine.a, LLVMMCJIT.a, LLVMRuntimeDyld.a, so they compile; (2) glslang on the build machine (`glslangValidator` not found); (3) an llvm-config for Mesa's Meson.
- MaK-WSL's running claim K229 (virgl, the gpu driver's 3D path, Mesa): this branch touches Mesa's software drivers' build only (build-mesa.sh's LLVM_JIT path, patches 05 and 06 in llvmpipe, gallivm, the draw module, lavapipe's target, one Vulkan runtime include); nothing of virgl or the gpu driver.

## What was built

### LLVM's JIT for TheTaaJ: `make llvm-jit64`

tools/build-llvm.py's `lib:` mode (as rustc's LLVM) builds into `build/llvm/x86_64-jit` the libraries a JIT needs - `lib:MCJIT lib:OrcJIT lib:X86CodeGen lib:X86AsmParser lib:X86Disassembler lib:MCDisassembler lib:BitWriter lib:Coroutines lib:Passes lib:ipo lib:InstCombine lib:ScalarOpts lib:TransformUtils` and all they need: 1769 files, 69 archives, 487 MB.
- **Its own tree:** LLVM_ENABLE_THREADS=1 (llvmpipe and lavapipe may compile on several threads; rustc's LLVM is built so too) and **LLVM_NATIVE_TARGET=1** (new, build-llvm.py): the six `LLVM_NATIVE_*` names in llvm-config.h, which CMake writes on a native build. Without them `InitializeNativeTarget()` - every JIT's first call, Mesa's `LLVMInitializeNativeTarget` - sets up nothing (Bugs 2). Both change every object, so llvm64's tree is not shared.
- **"This program" on TheTaaJ** (`Support/Unix/DynamicLibrary.inc`): EngineBuilder and LLJIT first open the program itself (`dlopen(nullptr)`); TheTaaJ's programs are static and stripped, and with no HAVE_DLOPEN LLVM said "dlopen() not supported" and made no engine (Bugs 1). On TheTaaJ `DLOpen(nullptr)` is now the program, and its symbols are a table of the C library's functions JIT code calls by name - the memory functions LLVM emits for its intrinsics, malloc's, and libm's float and double functions (llvm.sin, llvm.pow and the rest where there is no instruction). Anything else is given by name with AddSymbol, as anywhere. A library file is still refused.
- **The memory manager is LLVM's own**, unchanged: SectionMemoryManager's `mmap(PROT_READ|PROT_WRITE, MAP_PRIVATE|MAP_ANONYMOUS)`, the code written, `mprotect(PROT_READ|PROT_EXEC)` - libc passes it to MEMORY_PROTECT's READ_EXECUTE with the jit handle (jit-1); the kernel makes the pages read-only on every CPU, then runnable. Free space left in a code block is trimmed to whole pages by LLVM before the next section, so a section is never written into a page already code (one way holds).

### llvmjit (`ports/llvm/taaj/llvmjit.cpp`, `make llvmjit64`)

LLVM's JIT alone, the way Mesa drives it: f(a, b) = a * b + 7 and a loop summing 1..n built in LLVM's IR, compiled by **MCJIT** (EngineBuilder with SectionMemoryManager) and by **ORC** (LLJIT with an RTDyld layer and a SectionMemoryManager), and called. Then **W^X on the pages LLVM made code**: mprotect to RWX, RW and R - EACCES; LLVM's own `sys::Memory::protectMappedMemory(MF_READ|MF_WRITE|MF_EXEC)` - an error; and **the kernel itself, past libc** (MEMORY_PROTECT, 43): the code made read-write with every handle number below 256 (the jit handle among them) and every access number past read-execute (4-15, where "write and execute" would have to be) - all refused. f still returns 49 after. Its manifest says `uses jit`; its stack is 8 MiB (tools/set-stack.py, LLVM's tools' size).

### Mesa: llvmpipe beside softpipe, lavapipe, vkspin (`make mesa64`)

`make mesa64` (MESA_LLVM=yes, the default; `MESA_LLVM=no` builds softpipe alone as before) builds llvm-jit64 and host-glslang first and gives build-mesa.sh the JIT tree:
- **llvm-config** for Meson's config-tool method, written by build-mesa.sh: the version and components are the host LLVM's (the same release), the libraries every archive llvm-jit64 made (lld takes archives in any order), `--shared-mode` static, `--has-rtti` NO (so `-Dcpp_rtti=false`), no system libraries.
- Options: `-Dgallium-drivers=softpipe,llvmpipe -Dvulkan-drivers=swrast -Dllvm=enabled -Dshared-llvm=disabled -Ddraw-use-llvm=true -Dllvm-orcjit=false` (MCJIT, Mesa's default on x86_64). Mesa 25.0.7's gallivm compiled against LLVM 23.1.5 with no change.
- **05-llvmpipe-jit.patch - only with the jit handle:** gallivm's `lp_build_init` asks libc `__taaj_has_jit()` (jit-1) first; without it, it says once `gallivm: no jit handle (the program's manifest does not say \`uses jit\`): no code made at run time - llvmpipe off` and fails. `llvmpipe_create_screen` then makes no screen, so OSMesa's list (inline_sw_helper.h: GALLIUM_DRIVER, llvmpipe, softpipe) goes on to softpipe; the draw module's "use LLVM" answer is false too (softpipe's shader limits follow it); lavapipe has no device. drm.h's `sys/ioccom.h` left out on TheTaaJ (llvmpipe takes only drm_fourcc.h's format names from it).
- **06-lavapipe-static.patch:** lavapipe's target a static library, and vkspin an executable beside it when build-mesa.sh has copied `ports/mesa/vkspin.c` in (as osmesa-test, 03), so Meson works out the link. One upstream include missing (vk_device.c's FALLTHROUGH, util/compiler.h: only reached where the C library has no CLOCK_MONOTONIC_RAW).
- glspin, osmesa-test and vkspin get an 8 MiB stack (LLVM's code generator runs on the drawing thread). Meson does not know the LLVM archives (they come as words from llvm-config), so build-mesa.sh removes osmesa-test and vkspin from Meson's build when one is newer, and they are linked again (Bugs 4).
- **glspin** (`uses windows`, `uses jit`): llvmpipe by default; `--driver NAME` sets GALLIUM_DRIVER before the context (softpipe for mesa-test.sh's host hash, both in llvmpipe-test.sh); it says `renderer: ...`.
- **vkspin** (`uses windows`, `uses jit`): k230-vulkan-1's program, now linked with lavapipe on TheTaaJ.

### glslang 16.7.0 (`make host-glslang`, tools/build-host-glslang.sh)

The tag's source archive from GitHub, SHA-256 `68b6beb0d4575fdac61b0530a46a427993543124f751fd08954048b4bf6ec04e` (two downloads the same), built with the host's cmake into `host-tools/glslang-16.7.0/bin/glslangValidator` - compiler only (no SPIRV-Tools optimiser, no HLSL, no tests), the build tree removed after; a second run does nothing. Mesa's Vulkan runtime finds it first on PATH (build-mesa.sh, with LLVM_JIT).

## Measured

`make llvmpipe64-test` (KVM, 2 CPUs, QEMU's own CPU model: llvmpipe's vectors 128 bits), glspin 640x480, 200 frames each, softpipe and llvmpipe in the same boot; the window shown at the display's 100 a second, so "drawn" is the driver's own time. The machine was shared with other lanes' boots and builds (load varied), so each row is one boot:

| boot | softpipe, a frame | llvmpipe, a frame | speed-up | vkspin (lavapipe), a frame |
|---|---|---|---|---|
| KVM, first | 4351 us | 1249 us | **3.5x** | 3081 us |
| KVM, second | 2982 us | 685 us | **4.4x** | 729 us |
| TCG (the mutant runs' base) | 47523 us | 8057 us | 5.9x | 11138 us |

- The first frame, its shaders compiled: softpipe 12.6 / 6.6 ms, llvmpipe 111 / 41 ms (KVM, the two boots) - LLVM compiling them once.
- vkspin's device: "llvmpipe (LLVM 23.1.5, 128 bits), Vulkan 1.4.305".
- First frames: glspin on softpipe `9cced2df7a55f9e8` (the host's, mesa-3); on llvmpipe `6b53735a66239ed1`, the same in all four boots that drew it (two KVM, two TCG); 9725 of its 307200 pixels differ from softpipe's, by 150 levels at most, 1 by more than 16 (an edge pixel). vkspin `09b4196535156c61` - **the hash Linux's lavapipe gave in k230-vulkan-1** (Ubuntu's Mesa 26.0.8, LLVM 21.1.8): TheTaaJ's lavapipe draws the same bits.
- llvmjit: MCJIT's code in 1 section; the kernel accepted 0 of 256 read-write requests and 0 of 12x256 odd accesses on it.
- Sizes: llvm-jit64's tree 487 MB (69 archives, 1769 files, about 35 minutes at LLVM_JOBS=6 in the build slot); glspin and osmesa-test 54 MB each, vkspin 50 MB, llvmjit 28 MB; glslang's install 12 MB.

## Bugs

1. **MCJIT made no engine on TheTaaJ, and llvmpipe's glspin was killed by a page fault.**
   - Evidence: the first llvmpipe64-test: `llvmjit: WRONG: EngineBuilder made no MCJIT engine`, `llvmjit: MCJIT: dlopen() not supported on this platform`; glspin on llvmpipe: `[process] page fault at 0x671b3d in user mode`, `"glspin" killed: page fault`.
   - Cause: EngineBuilder::create first calls `sys::DynamicLibrary::LoadLibraryPermanently(nullptr)` (the program's own symbols) and gives up if it fails; ports/llvm's config has no HAVE_DLOPEN (TheTaaJ's dlopen loads only imaged's libraries), so DLOpen always failed. gallivm does not stop when its engine is not made, and llvmpipe went on with none.
   - Fix: DynamicLibrary.inc's TheTaaJ arm (What was built).
   - Proof: the next boot got past it, to Bug 2.
2. **Then "Unable to find target for this triple (no targets are registered)".**
   - Evidence: the second boot: `llvmjit: MCJIT: Unable to find target for this triple (no targets are registered)`; glspin killed at the same address.
   - Cause: `InitializeNativeTarget()` is `#ifdef LLVM_NATIVE_TARGET`, and build-llvm.py wrote llvm-config.h for a cross build: LLVM_NATIVE_ARCH set, the six LLVM_NATIVE_* names not, so it returned "failed" and registered nothing.
   - Fix: LLVM_NATIVE_TARGET=1 for llvm-jit64's tree.
   - Proof: the next boot: MCJIT's 49 and 5050, glspin "renderer: llvmpipe (LLVM 23.1.5, 128 bits)" drawing 200 frames.
3. **Two of Mesa's files did not compile for TheTaaJ.**
   - Evidence: `drm-uapi/drm.h:47:10: fatal error: 'sys/ioccom.h' file not found` (lp_texture.c, through drm_fourcc.h); `vk_device.c:607:7: error: use of undeclared identifier 'FALLTHROUGH'`.
   - Cause: drm.h takes every system that is not Linux for a BSD; vk_device.c uses FALLTHROUGH only in the arm for a C library with neither CLOCK_MONOTONIC_RAW nor CLOCK_MONOTONIC_FAST, and never includes util/compiler.h - on Linux and the BSDs that arm is not compiled.
   - Fix: patches 05 and 06.
   - Proof: Mesa builds, llvmpipe and lavapipe with it (the build's 1100-odd steps).
4. **osmesa-test kept its old LLVM after llvm-jit64 was rebuilt.**
   - Evidence: after the DynamicLibrary fix, `make mesa64` linked glspin again (38727848 -> 38731944 bytes) but osmesa-test kept its size, 38715192 bytes, to the byte.
   - Cause: Meson links osmesa-test with the archives llvm-config names as words, which it does not track; build-mesa.sh's own glspin link looks at them (`stale`).
   - Fix: build-mesa.sh removes osmesa-test and vkspin from Meson's build directory when an LLVM archive is newer, so ninja links them again.
   - Proof: after LLVM_NATIVE_TARGET's rebuild of llvm-jit64, `make mesa64` linked osmesa-test again (38715192 -> 53826632 bytes) and it booted with the new LLVM.

5. **ORC's LLJIT could not be made: "Native platforms require a process symbols JITDylib".**
   - Evidence: the third boot (MCJIT's 49 and 5050 now there): `llvmjit: WRONG: LLJIT could not be made`, `llvmjit: ORC: Native platforms require a process symbols JITDylib`.
   - Cause: llvmjit's own: it turned LLJIT's process symbols off (`setLinkProcessSymbolsByDefault(false)`, written while "this program" could not be opened), and LLJIT's default platform needs them.
   - Fix: left on - on TheTaaJ they are now DynamicLibrary.inc's table.
   - Proof: `llvmjit: ORC (LLJIT, RTDyld): f(6, 7) = 49, g(0.5) = 0.958851` in every boot since.
6. **vkspin jumped to address 0 before its first line.**
   - Evidence: the third boot: `[process] page fault at 0x0 in user mode`, `user instruction fetch at 0x0: page not present`, `"vkspin" killed: page fault`, no `[vkspin]` line.
   - Cause: Mesa's Vulkan runtime reaches entry points (the driver's and its own `vk_common_*`) through weak references, so that a driver may leave any out; a weak reference takes nothing out of an archive. Mesa links its runtime `--whole-archive` (meson.build says why) and lavapipe is a shared library; 06's first vkspin linked the static libvulkan_lvp.a as a part, and every entry point nothing else used was a null pointer.
   - Fix: vkspin `link_whole : libvulkan_lvp` (06-lavapipe-static.patch).
   - Proof: the next boot: `[vkspin] llvmpipe (LLVM 23.1.5, 128 bits), Vulkan 1.4.305`, first frame hash 09b4196535156c61 (Linux's), 200 frames, closed.
7. **mesa64-test could not make its disk any more.**
   - Evidence: `put: file would exceed the maximum size`, `FAIL: cannot put osmesa-test on the disk` (the first mesa64-test of the branch).
   - Cause: mesa-test.sh's 48 MiB disk was sized for softpipe's 13 MB programs; with LLVM they are 54 MB.
   - Fix: 160 MiB (mesa-test.sh), and llvmpipe-test.sh's 256 MiB for its four.
   - Proof: mesa64-test passed (the second run).
8. **Two of llvmpipe-test's own checks were wrong, and one mutant showed a check missing.**
   - Evidence: the first full boot (TCG) failed with everything drawn: "vkspin's first frame on the screen is not glspin's cube: 63337 of 307200 pixels differ, by 46 levels at most"; and the 3072-pixel allowance for llvmpipe against softpipe was 300 times the 1 pixel measured. Mutant B6 (DLSym's table never matching) passed the boot.
   - Cause: vkspin lights the cube with its own shader, not GL's fixed-function lighting: the same shape, colours up to 46 levels off - comparing it at 16 levels was the test's error; its bits are fixed by Linux's hash instead. Nothing booted called a C library function by name from JIT code (gallivm's math is inline), so the table was never used.
   - Fix: vkspin's hash must be Linux's 09b4196535156c61 and its screen near glspin's at 64 levels; llvmpipe's hash is pinned (for 128-bit llvmpipe) and at most 100 pixels may be more than 16 levels from softpipe's; llvmjit compiles g(x) = 2 sin(x) calling sin by name, by MCJIT and by ORC.
   - Proof: llvmpipe64-test passed twice under KVM with the same hashes; B6 rebuilt and booted: killed.

## Tests

- **`make llvmpipe64-test`** (new; in test64 where Mesa is built, with MESA_LLVM=yes): one boot, SMP=2, a 256 MiB disk with the four programs.
  - `llvmjit`: MCJIT's f(6, 7) = 49, sum(100) = 5050, g(0.5) = 2 sin(0.5) through the C library's sin by name; ORC's f and g; **W^X**: mprotect RWX, RW and R of LLVM's code EACCES, LLVM's protectMappedMemory(RWX) an error, and the kernel itself (raw MEMORY_PROTECT) refusing the code read-write with every handle below 256 and every access 4-15; f still 49 after; "N checks, all passed", exit 0.
  - `osmesa-test` (no manifest, so **no jit handle**): "gallivm: no jit handle ..." said, renderer softpipe, the host's hash a8574d7c2aa91e15, ok, exit 0 - the GL program without the right falls back to softpipe and says why.
  - `glspin --driver softpipe` then `glspin` (llvmpipe): renderer named each time, softpipe's first frame the host's hash, llvmpipe's 6b53735a66239ed1 and not softpipe's, the two screens `near` (at most 100 pixels more than 16 levels apart), both closed by Alt+F4 and exit 0; then the frame times and the speed-up.
  - `vkspin` (lavapipe): device "llvmpipe (LLVM 23.1.5, N bits), Vulkan 1.x", first frame hash 09b4196535156c61 (Linux's), its screen near glspin's llvmpipe one (at most 100 pixels more than 64 levels apart: same cube, vkspin's own lighting), closed, exit 0, timed.
- **`make mesa64-test`** (glspin now `--driver softpipe`: the host hash checks stand); its disk grew from 48 to 160 MiB (the programs are 54 MB with LLVM: Bugs 7).
- **`make jit64-test`, `gui64-test`, `boot64-test`, `quickboot64-test`**: passed on this branch (jit-1's kernel and libc half, merged in, unchanged).
- **Host:** `cd servicefile && cargo test --release` (54 + 6: the list of manifests that say `uses jit` is glspin, jitcheck, llvmjit, vkspin; no service is granted jit); `python3 ports/mesa/glspin-check-test.py` (7 cases of `near`); `sh -n` on every script; build-host-glslang.sh run twice (the second does nothing) and its glslangValidator compiled a vertex shader to SPIR-V (magic 07230203).
- **Builds reproducible:** after the mutants, `make mesa64 llvmjit64` gave osmesa-test, glspin, vkspin and llvmjit identical (`cmp`) to the ones booted.

### Hand mutants

Booted ones each built into build/k230-mut/NAME (the source changed, `make mesa64 llvmjit64`, the programs copied, the source put back), run by llvmpipe-test.sh (TCG) one after another in one boot slot:

| | mutant | result |
|---|---|---|
| B1 | lp_build_init's jit question removed | killed: osmesa-test "GL_RENDERER is not softpipe" (llvmpipe chosen without the right) |
| B2 | llvmpipe_create_screen's lp_build_init check removed | killed: osmesa-test "OSMesaCreateContextExt gave no context" - no fallback |
| B3 | the draw module's `&& lp_build_init()` removed | **survived** - see below |
| B4 | glspin's `--driver` ignored | killed: "glspin --driver softpipe did not draw with softpipe" |
| B5 | DLOpen(nullptr) not the program | killed: llvmjit "EngineBuilder made no MCJIT engine" (and glspin crashed) |
| B6 | DLSym's table never matching | killed: llvmjit's g jumped to address 0 (sin not found), "MCJIT's code did not call the C library's sin" - after llvmjit was given g (it first survived: Bugs 8) |
| B7 | glspin's 8 MiB stack not set | **survived** - see below |

Host mutants: glspin-check.py's `near` - `>=` for the levels, `>=` for the pixels, the grip not left out, the grip off by one, the size check removed: 5 of 5 killed by glspin-check-test.py. The servicefile list - vkspin's `uses jit` removed, and a bad `uses jit from system` line in glspin's manifest: both killed (`who_may_make_code_says_so`, `the_manifests_the_shell_is_built_with_are_right`).

- **B3 survived:** without the jit handle the draw module still makes no LLVM code - `draw_llvm_create` asks lp_build_init itself and falls back to the interpreter - so nothing drawn changes; what the patch's line changes is softpipe's reported vertex shader limits (gallivm's instead of the interpreter's), which osmesa-test's triangle does not reach. Kept: the limits should be those of what runs.
- **B7 survived:** glspin's scene ran on llvmpipe with the default 64 KiB main stack - llvmpipe compiles on its own threads (their stacks are not this one). The 8 MiB stays for osmesa-test and vkspin, whose compiles run on the calling thread in some paths, as LLVM's tools have it; not shown needed by this scene.

## Not done

- **`make vulkan-host`** (the same Mesa 25.0.7 and LLVM 23.1.5 on Linux, for reference pictures): the host's LLVM (host-tools) is built without ExecutionEngine and static libraries. Not needed for vkspin - its first frame is Linux's own to the bit - but llvmpipe's glspin frame has no host reference: its hash is TheTaaJ's own (pinned for QEMU's CPU model), and it is checked near softpipe's.
- **AArch64:** llvm-jit for AArch64 and Mesa with llvmpipe there (`make mesa-aarch64` stays softpipe: build-mesa.sh's LLVM_JIT is given on the PC only). jit-1's kernel half is there for AArch64.
- **JITLink's in-process memory manager** (ORC's default on x86_64 ELF in LLVM 23) gives code back by making it read-write again when it is freed, which the kernel refuses (one way). llvmjit uses RTDyld (SectionMemoryManager) for ORC, and Mesa uses MCJIT (`-Dllvm-orcjit=false`). Mesa's ORC path would need a memory manager that unmaps instead.
- **Freed code is not reused:** SectionMemoryManager's code pages, once read-execute, stay so until the engine is gone (it unmaps them then). A program that makes many shaders keeps their pages - as on Linux.
- **The jit handle's lavapipe case without the handle** (vkspin with no `uses jit`): lp_build_init says no, and lavapipe should find no device; not booted (vkspin's manifest has the handle).
- **glmark2** and the scores against Linux's llvmpipe (docs/gl.md's Measures: next).
- **test64's first run where Mesa is built softpipe-only:** `MESA_LLVM=yes` is the default, so test64 (TEST64_MESA=auto) builds llvm-jit64 (about half an hour at LLVM_JOBS=6, 487 MB) and Mesa again with llvmpipe, and runs llvmpipe64-test. `MESA_LLVM=no` keeps the old softpipe build.
- K216's shared libraries: each of glspin, osmesa-test and vkspin carries LLVM (about 50 MB each).

## The goals

- Safe: W^X is never weakened - LLVM's code pages go read-write to read-execute through the kernel's one-way path, and llvmjit shows the kernel refusing them writable with any handle; the jit right goes to three programs whose manifests say so (glspin, llvmjit, vkspin; servicefile's list says who), and a GL program without it is told and draws with softpipe.
- Portable: Mesa's and LLVM's own code - SectionMemoryManager unchanged, gallivm unchanged but for the jit question; vkspin the same file on Linux and TheTaaJ.
- Modular: the JIT is a library in the program; the window still sees finished pixels.
- Fast: glspin draws 3.5-4.4 times faster on llvmpipe than on softpipe under KVM (5.9 under TCG); vkspin on lavapipe draws a frame in 0.7-3 ms. The first frame pays LLVM's compile (41-111 ms).

## Testing note

- How to test: `make llvmpipe64-test` (it builds llvm-jit64 first, about half an hour once, then Mesa with llvmpipe and lavapipe, and host-glslang); it prints llvmjit's check count, osmesa-test's fallback, both glspin frame times with the speed-up, and vkspin's hash and time. Also `make mesa64-test` (softpipe, the host's hashes), `make jit64-test`; host: `cd servicefile && cargo test --release`, `python3 ports/mesa/glspin-check-test.py`.
- By hand: on the desktop, `glspin` (llvmpipe; its first line in the log says the renderer), `glspin --driver softpipe`, `vkspin`, `llvmjit`; a program without `uses jit` (osmesa-test) says "gallivm: no jit handle ..." and draws with softpipe.
- What changed for other lanes: `make mesa64` builds llvm-jit64 and glslang first and links LLVM into glspin and osmesa-test (54 MB each); `MESA_LLVM=no` builds as before. test64 runs llvmpipe64-test where Mesa is built.
- MaK-WSL's running K229 claim (virgl, the gpu driver's 3D path, Mesa) overlaps in Mesa: this branch touches only the software drivers' build (llvmpipe, gallivm, the draw module, lavapipe's target, one Vulkan runtime include, drm.h's include) through patches 05 and 06 and build-mesa.sh's LLVM_JIT path; nothing of virgl or the gpu driver.
- Reviewed: the whole `git diff` (TheTaaJ; TheKernel has nothing beyond jit-1's merge) read as a reviewer before the commit - the jit right only by manifest (three new users, servicefile's list says them; manifests are chosen by program name, jit-1's design); gallivm's question asked before any LLVM use, in llvmpipe's screen and in the draw module, so a program without the handle never reaches mprotect(PROT_EXEC); W^X never loosened (SectionMemoryManager unchanged; llvmjit shows the kernel refusing the code writable); DynamicLibrary.inc's table only C library functions, a library file still refused, `Handle` checked; build-mesa.sh's error paths (no JIT tree, no host llvm-config, no glslang: each a message and exit 1) and `set -eu` with `[ -z ] ||` forms; the llvm-config script answers an unknown option with an error, not silence; build-host-glslang.sh checks the SHA-256 before extracting and the version after installing, the download under a lock; llvmpipe-test.sh's checks each with a message, hashes pinned only where they are stable (128-bit llvmpipe). Found and fixed in review: llvmjit had turned ORC's process symbols off (Bugs 5); vkspin's manifest promised a "says so" no boot shows (reworded); the test's thresholds (Bugs 8); tools/set-stack.py left a __pycache__ in tools/ (now `dont_write_bytecode`). Found and left: B3 and B7 survive (Hand mutants: explained); a test64 run where Mesa was built softpipe-only now builds llvm-jit64 (Not done).
