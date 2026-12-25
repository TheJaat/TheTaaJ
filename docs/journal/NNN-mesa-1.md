# mesa-1 (K230): Mesa 25.0.7's softpipe behind OSMesa, built for TheTaaJ; libc's gaps for it filled

*Journal entry · MaK-WSL, 2026-12-24. On `night-r5-1` (e73f90a76). TheTaaJ only (no kernel change): `ports/mesa`, `tools/build-mesa.sh`, the Makefile's `mesa64` and `mesa-host`, libc (assert.h, alloca.h, stdlib.h, elf.h, stdio.h/stdio.c, pthread.h/threads.rs, threads.c, unistd.h/descriptors.rs), libc's stdio host test and `clib.c`, docs/gl.md, K230's row.*

## Why

K230 ("OpenGL and Vulkan for programs") had TheTaaJ's own GL ES 2 rasteriser (entries 410, 420) and nothing a ported program could call: no GLSL, no C API. The user's decision of 2026-12-24: port Mesa, its software renderer first, then virgl and real cards, Vulkan later. This is the first step: Mesa built for TheTaaJ, as far as a program that draws.

## Design

**Which Mesa.** 25.0.7, the last release of the 25.0 series and the last Mesa with **OSMesa** (25.1 removed it). OSMesa is the smallest API surface there is: `OSMesaCreateContextExt`, `OSMesaMakeCurrent(buffer)`, and a program draws with GL into its own memory. It needs no window system, no EGL platform and no winsys of TheTaaJ's, so it is the shortest path to a first rendered triangle. It is a first step, not the end: the next one moves to a current Mesa with an **EGL platform for TheTaaJ** (see "What is next").

**Which parts.** gallium's **softpipe** (Mesa's renderer with no JIT), Mesa's GL front end (desktop OpenGL, compatibility and core profiles), the GLSL compiler, NIR, the draw module, and the OSMesa front end and target, all built static. Not **llvmpipe**: it compiles shaders with LLVM at run time, so it needs LLVM in the program and executable memory made at run time, the W^X question docs/gl.md left open. TheTaaJ builds LLVM itself (ports/llvm), so llvmpipe can use TheTaaJ's LLVM later, once that is decided. Not GL ES: Mesa 25.0 builds GL ES only with a shared glapi ("Feature gles1 cannot be disabled: OpengGL ES 1.x requires shared-glapi"), and OSMesa makes desktop-GL contexts only.

**The build.** Mesa's own, Meson's, with a cross file for TheTaaJ (`OUT/machine.ini`), as cmake64 builds CMake with CMake's own files. The build needs Meson and Mako (Mesa writes many of its sources with Python and Mako), and this host has neither. Both are pure Python, so `tools/build-mesa.sh` downloads them once into host-tools/ beside Mesa's release, pinned and checked by SHA-256 as every port's source is, and runs them from their unpacked wheels with the host's python3. Nothing is installed on the host. PyYAML and packaging are the host's (Ubuntu has them; the script says so if not).

**The compiler.** `ports/mesa/taaj-cc`, given to Meson for C and C++. It uses clang to compile and ld.lld to link, with TheTaaJ's flags, its C library and libc++, as netsurf's and cmake's links are. The clang driver, told `--target=x86_64-unknown-none-elf`, would link with the host's gcc. Meson links small programs while it configures (`cc.has_function`, `cc.links`), and ld.lld refuses an undefined symbol, so what Mesa's configuration finds is what TheTaaJ's libc.a has: thrd_create, dl_iterate_phdr, getrandom, posix_memalign and pthread_setaffinity_np are found; qsort_r, reallocarray, memfd_create, secure_getenv, fmemopen and strtod_l are not, and Mesa uses its own fallbacks.

**The flags.** TheTaaJ's TAAJ_CFLAGS and TAAJ_CXXFLAGS, without `-std=` (Mesa says c11 and c++17), without `-Wall -Wextra -Werror` (TheTaaJ's own code's), and without `-ffreestanding`. Mesa is hosted code, and -ffreestanding also means -fno-builtin, which turns every small memcpy and memset of a span or a pixel into a call. Plus `-D__TAAJ__`, as the C++ and CMake ports say it, and a prefix map so the bytes do not depend on the build directory.

**Mesa told of TheTaaJ** (`patches/02-taaj-os.patch`). `util/detect_os.h` gets `DETECT_OS_TAAJ` (from `__TAAJ__`), a POSIX system. Without it, util's os_misc.c and os_time.c stop with "unexpected platform" and "Unsupported OS". Three answers are TheTaaJ's own:
- The machine's memory is unknown: a program here cannot ask it, since the kernel's figures need the system's capability. Softpipe then reports 0 MB of video memory, which its callers allow.
- There are no per-thread CPU clocks: `util_thread_get_time_nano` says 0, as on managarm. It is used only by the HUD.
- Threads have no names: `u_thread_setname` does nothing, rather than `#warning`.

**Static.** TheTaaJ's programs are static. `-Ddefault_library=static`, and OSMesa's target asks for a shared library by name, so `patches/01-osmesa-static.patch` makes it Meson's `library`. The program is linked by Meson too (`patches/03-osmesa-test.patch` builds ports/mesa/osmesa-test.c beside libOSMesa.a when the script has copied it in). Meson then knows the whole chain of static libraries under libOSMesa.a and their order, and that C++ is among them, so it links with taaj-cc's C++ mode: cxx.ld, libc++.

**Threads.** Mesa uses C11's threads. It trusts a system's `<threads.h>` only on Android, so elsewhere it builds its own over pthreads (`src/c11/impl/threads_posix.c`). TheTaaJ's pthreads have everything that needs but `pthread_mutex_timedlock`, which is added (below). A rendering thread is not started by OSMesa with softpipe.

**How it relates to `gl`, the GL ES 2 rasteriser (410, 420).** Both are kept:
- `gl` (Rust) is for TheTaaJ's own programs and services. `gldemo` and a compositor's effects use it: shaders in Rust compiled into the program, no GLSL compiler in the process, small and fast.
- Mesa is for ported C and C++ programs written to OpenGL: real GLSL, the whole GL API. osmesa-test is 13 MB, and softpipe is slower than `gl` per pixel until llvmpipe.

docs/gl.md says so.

## What builds

- **All of Mesa's 878 build steps, for TheTaaJ.** `make mesa64` (with `JOBS=1` here: ~17 minutes) gives `libOSMesa.a`, the static libraries under it, and **`osmesa-test`, linked**: 13,195,624 bytes, ELF EXEC at 4 MiB (cxx.ld), with a PT_TLS segment (Mesa's current context is thread-local) and libc's `.note.taaj`. Two warnings in the whole build, both Mesa's own: u_process.c's "Per application configuration won't work with your OS version" (no drirc on TheTaaJ, as intended), and a constant conversion in st_atom_framebuffer.c that clang reports on Linux too.
- **The same Mesa for the host** (`make mesa-host`), with the same options, patches and clang (LLVM 23), runs osmesa-test on Linux. Its picture is the one TheTaaJ's must equal (Tests).

## Bugs

1. **TheTaaJ's assert.h had no `static_assert`.**
   - Evidence: the first full build (`ninja -k 0`) failed 3,923 times with "call to undeclared function 'static_assert'", and the file-scope ones with "type specifier missing" (ralloc.c:722, tgsi_exec.c:76, st_draw.c:69).
   - Cause: C11 7.2 says `<assert.h>` defines `static_assert` as `_Static_assert`. libc's assert.h defined only `assert`.
   - Fix: the macro, for C11 and C17 only: in C23 and C++ it is a keyword.
   - Proof: no such error in the next build. Mesa's files include assert.h through util/macros.h.
2. **No `alloca` from `<stdlib.h>`, and no `<alloca.h>`.**
   - Evidence: "call to undeclared function 'alloca'" in nir_from_ssa.c, spirv_to_nir.c, feedback.c, shaderapi.c and seven more, with "incompatible integer to pointer conversion" after each.
   - Cause: Mesa's c99_alloca.h includes `<stdlib.h>` for it on every Unix but Solaris and Cygwin, as glibc's and musl's stdlib.h include alloca.h.
   - Fix: libc/include/alloca.h (`__builtin_alloca`, which tcc's tccdefs.h has too), included by stdlib.h.
   - Proof: no such error in the next build; libc64 builds.
3. **elf.h had no `Elf64_Nhdr`.**
   - Evidence: util/build_id.c: "unknown type name 'Elf64_Nhdr'", then "no member named 'n_descsz'".
   - Cause: elf.h held only what link.h and getauxval needed.
   - Fix: `Elf64_Nhdr` and `NT_GNU_BUILD_ID`.
   - Proof: build_id.c compiles.
4. **No `open_memstream`.**
   - Evidence: util/memstream.c:67: "call to undeclared function 'open_memstream'".
   - Cause: libc's streams were all on descriptors.
   - Fix: a stream kind with no descriptor (`MEMORY`) whose `send` copies into memory it grows (at least doubling). The caller's pointer and size are told at every fflush and fclose, as POSIX says. fseek and ftell move within it; a write after a move past the end leaves zeros between; fileno says EBADF; it cannot be read. Only `send`, the moves, fflush, fclose and fileno know the kind.
   - Proof: libc's stdio host test, against glibc (Tests).
5. **No `pthread_mutex_timedlock`, and C11's `mtx_timedlock` tried the lock every millisecond.**
   - Evidence: threads_posix.c:206: "call to undeclared function 'pthread_mutex_timedlock'". threads.c's own comment said "There is no pthread_mutex_timedlock yet: the lock is tried, and ... tried again a millisecond later".
   - Fix: `pthread_mutex_timedlock` in threads.rs. It does pthread_mutex_lock's wait, but on `futex_wait_ns` with the deadline (or the shared futex for a process-shared mutex), and ETIMEDOUT when the deadline passes. A free mutex is taken whatever the deadline; its owner gets EDEADLK; a bad deadline is EINVAL only when there is waiting to do (POSIX). The untimed path is unchanged: its sleep is the same call as before.
   - A waiter that times out cannot swallow an unlock's wake meant for another waiter: the kernel's futex wait reports a wake that chose it as woken, never as timed out (kernel64/src/futex.rs, `wait_at`). `mtx_timedlock` is now this function: the kernel waits, not a loop.
   - Proof: compiled into libc.a; checks added to clib.c (Tests). Not run: they need a boot.
6. **No `sync`.**
   - Evidence: driver_ddebug/dd_draw.c:704: "call to undeclared function 'sync'".
   - Fix: `sync()` asks every file this program has open as fsync asks one. A file service holds a new small file until its next change or a request on its channel (smallfiles-3), and fsync's fstat-request is what makes it write. Other programs' files are theirs to fsync; POSIX gives sync no failure to report.
   - Proof: compiled into libc.a; Mesa links. Not run.
7. **Mesa did not know TheTaaJ.**
   - Evidence: "unexpected platform in os_sysinfo.c" (os_misc.c:80, :336, :436), "Unsupported OS" (os_time.c:51, :84), "use of undeclared identifier 'NULL'" (u_dl.c, whose includes are only for known systems), "call to undeclared function 'mkdir'" (dd_util.h's includes, the same), and pthread_getcpuclockid (u_thread.c:161).
   - Fix: patches/02-taaj-os.patch (Design).
   - Proof: none of these in the next build.
8. **Meson run as `python3 -c ...` broke the build's own steps** (build-mesa.sh's first version).
   - Evidence: `[1/876] ... FAILED: [code=127]`, `/bin/sh: 1: .../TheTaaJ-wt-sigq/-c: not found`.
   - Cause: Meson writes the command it was started with into build.ninja, for the generators it wraps, and a `-c` script has no path.
   - Fix: Meson runs from a three-line `meson.py` beside its package.
   - Proof: the build's 878 steps ran.
9. **The host build (glibc 2.43) failed where TheTaaJ's did not.**
   - Evidence, first: threads_posix.c: "typedef redefinition with different types ('pthread_once_t' (aka 'int') vs '__once_flag')". Cause: glibc 2.41 and later declare C23's `once_flag` and `call_once` in stdlib.h, and Mesa 25.0 defines its own. Fix: patches/04-c11-system-once-flag.patch uses the C library's when its stdlib.h has them (`ONCE_FLAG_INIT` defined). TheTaaJ's libc keeps them in threads.h, so nothing changes there.
   - Evidence, second: blob.c:344, u_printf.c:73 and enums.c:7777: "discards qualifiers [-Werror,-Wincompatible-pointer-types-discards-qualifiers]". Cause: glibc 2.43 gives memchr, strchr and bsearch C23's const-keeping types, and Mesa's `-Werror=incompatible-pointer-types` makes it an error. Fix: for the host build only, `-Wno-error=` for that one warning. The code is right, and TheTaaJ's headers have C11's types.
   - Proof: the host build (Tests).
10. **The open_memstream test first compared what is not the same everywhere.**
    - Evidence: "step 4 of the memory script: host 1, ours 0", then "step 18: host 12, ours 3015".
    - Cause, step 4: fputs's answer, which C leaves to the library (any non-negative number).
    - Cause, step 18: glibc's SEEK_END on a memory stream. After a move back and a write, glibc counts from where it last wrote (12). POSIX's "current buffer length" and musl count from the furthest written (3015).
    - Fix: the script compares `fputs(...) >= 0`, and moves past the end with SEEK_SET. TheTaaJ's SEEK_END is checked by itself, against POSIX: `SEEK_END: from the furthest written`.
    - Proof: 161 checks pass.

## Tests

Only what was run, all on MaK-WSL, 2026-12-24, every build under `systemd-run ... CPUQuota=100% ... nice -n 19` with one job:

- **libc's stdio host test** (`libc-test`'s stdio part: stdio.c compiled for the host and renamed, under ASan and UBSan): **161 checks, all passed** (158 before this step's three new ones were added). The new open_memstream script runs the same calls on glibc's open_memstream and on TheTaaJ's, and they must agree step by step: fflush of an empty stream, fputs and fprintf, 3,000 fputc past the buffer (the memory grows while bytes wait), a move back and an overwrite, a move past the end and a write (zeros between), a move before the start (EINVAL), fclose. They must also leave the same bytes. Checked of TheTaaJ's alone:
  - SEEK_END from the furthest written;
  - fflush's size after a move back;
  - NULL pointer: EINVAL;
  - fileno: EBADF;
  - no reading;
  - fclose makes no write and no close.
- **`make libc-test`** (all of it, host only): passed - its Rust module tests, format, stdio (161), stdlib, wide, unix, inet (275,635), mem, math, libm, scan, float, complex, time - with alloca.h now in stdlib.h and the other header changes.
- **`make libc64`**: libc.a built with the new functions (`llvm-nm`: `pthread_mutex_timedlock`, `open_memstream`, `mtx_timedlock`, `sync` defined).
- **clib.c and threads.c compiled** with TAAJ_CFLAGS (`-Werror`). Not linked or run: clib runs in `boot64-test`.
- **`make mesa64`'s script, from a fresh tree** (unpack, the four patches, configure, 878 steps, link): osmesa-test linked, 13,195,624 bytes; then `make mesa64` itself (nothing left to build).
- **`make mesa-host`** (the same Mesa, options, patches and clang, for Linux): it builds, and its osmesa-test prints `[osmesa-test] softpipe, 3.3 (Compatibility Profile) Mesa 25.0.7: 64x64, 1152 pixels of the triangle, hash a8574d7c2aa91e15`. With that hash written into osmesa-test.c as EXPECTED_HASH, it ends `[osmesa-test] ok`; before it, every check but the hash passed. The picture was looked at (made into a PNG): the dark blue clear, and a triangle red at the bottom left, green at the bottom right and blue at the top, blended between.
- **Not booted.** No QEMU was run: this step was build-only (another machine's test runs held the test lock at times; boots are left to a test run).

## What is next

1. **A boot test, `mesa64-test`**, as cxx64-test runs the C++ programs (kernel64/scripts/cxx-test.sh): osmesa-test put on the test disk, run in a boot, `[osmesa-test] ok` waited for. clib's new pthread_mutex_timedlock checks need no new test: `boot64-test` runs clib as it is.
2. **A current Mesa with an EGL platform for TheTaaJ.** Mesa's EGL with a "taaj" platform whose software winsys presents into the display service's window buffer, as Mesa's X11 and Wayland software paths do (a `sw_winsys` displaytarget being the window's pixels). Then GL ES 2 and 3 too (a shared glapi, or Mesa's static one).
3. **llvmpipe** with TheTaaJ's own LLVM (ports/llvm), after the decision on executable memory for a JIT (docs/gl.md, K216).
4. AArch64 (`mesa-aarch64`), once x86_64 renders.
5. virgl over virtio-gpu, then real cards; Vulkan (lavapipe) later.

## The goals

- Portable: OpenGL programs written for Linux can be built for TheTaaJ with real GLSL. Mesa itself is built by its own build, unchanged but for four small patches, each with its reason.
- Modular: Mesa runs inside the program that draws, in its own memory. Nothing new crosses a process boundary, and the display service sees only pixels, as with `gl`.
- Reliable and safe: libc's additions are POSIX's and C's own functions, written to the standard and tested on the host against glibc where the two agree. pthread_mutex_timedlock relies on the kernel's guarantee that a wake is never lost to a timeout.
- Fast: not yet. softpipe interprets shaders. llvmpipe, then the GPU, are the paths to speed (What is next).

## Testing note

Not booted. Building it, on any machine with network and LLVM 23 (`make host-llvm`):

```
make mesa-host      # Mesa for Linux; ends "[osmesa-test] ok"
make mesa64         # Mesa for TheTaaJ; ends "build/mesa/x86_64/osmesa-test (13195624 bytes)" or near it
```

The first build downloads Mesa 25.0.7 (47 MB), Meson 1.13.1 and Mako 1.4.3 into host-tools/, each checked by SHA-256. The host's python3 needs PyYAML and packaging. A build takes about 17 minutes on one core.

Nothing puts osmesa-test on a disk yet: that is `mesa64-test`, the next step (What is next). That test should put `build/mesa/x86_64/osmesa-test` on its disk, as cxx64-test does its programs (kernel64/scripts/cxx-test.sh), run it in a boot, and see:

```
[osmesa-test] softpipe, 3.3 (Compatibility Profile) Mesa 25.0.7: 64x64, 1152 pixels of the triangle, hash a8574d7c2aa91e15
[osmesa-test] ok
```

clib, which `boot64-test` runs (EXPECT_C's `library: N checks, all passed`), now has four more checks of pthread_mutex_timedlock. A failure prints `clib: FAILED:` and one of:

- `pthread_mutex_timedlock takes a free mutex at once`
- `and says EDEADLK to its owner`
- `a deadline that is not a time, held: EINVAL`
- `pthread_mutex_timedlock gets a mutex let go before its deadline`

C11's `mtx_timedlock times out while another thread holds it` now waits in the kernel rather than polling, and must still pass.
