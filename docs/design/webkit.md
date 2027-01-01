# WebKit's WPE port on TheTaaJ (K235, step 2): the design

*Design note · TheJat-WSL, 2026-12-31, branch `webkit-1` (on main fab70a843) · Phase 0: no code, nothing ported. On 2026-12-29 the user chose the engine: **WebKit, its WPE port**, in place of the Servo that docs/browser.md named. The order is K235's row (docs/items/era-19.md): "pages drawn without the JIT first (K216's shared libraries solid before), then the JIT ..., then video". Facts about WebKit below were read from the release's own files; paths are inside the release. Estimates are marked **(estimate)**, and the phases that follow measure them. An independent review checked this note against the sources, and its findings are folded in.*

## 1. Which release, and how it is built

**WPE WebKit 2.54.6** (released 2026-12-23): `https://wpewebkit.org/releases/wpewebkit-2.54.6.tar.xz`. It is 47.3 MiB packed and 546 MB unpacked, sha256 `4f13364740c9fb2d406fb838f5d0369cfc7e9e8037fee5f42b3c7283ac36ffcb`. The hash is the one in the `.sums` file beside the tarball, and it matches; that file comes from the same server, so it is a checksum, not a signature.

- **Why 2.54.** It is the current stable series. WPE and WebKitGTK make a stable series every six months (2.54.0 came on 2026-09-16), and its point releases carry the security fixes (WebKit's WSA advisories). 2.56 is due about March 2027. The port follows 2.54.x point releases, then moves to 2.56 with its patch rebased. That is one move every six months, not a fork.
- **Why it suits a new OS.** Three changes of the last two years make 2.54 easier than any older release:
  - **WPEPlatform** (`Source/WebKit/WPEPlatform`), WPE's own platform API. 2.54.0 added a tutorial on writing new platforms. A TheTaaJ platform is one in-tree directory beside `headless/`, `drm/` and `wayland/`, registered with `g_type_ensure` (`WPEExtensions.cpp`) rather than loaded as a module from a directory with dlopen. With `ENABLE_WPE_LEGACY_API=OFF`, libwpe and wpebackend-fdo (Wayland) are not needed.
  - **Skia** is the only 2D library (`OptionsWPE.cmake`: `USE_CAIRO FALSE`, `USE_SKIA ON`). It is bundled in `Source/ThirdParty/skia` and paints on the CPU. No cairo or pixman port is needed.
  - **A shared-memory frame path.** When hardware acceleration is off, the Web process paints into shared memory and sends the handle to the UI process (`AcceleratedSurface::RenderTargetSHMImage`, `SwapChain::Type::SharedMemory`). The UI process receives it as a `WPEBufferSHM`.
- **How it is built.** As Qt is (`tools/build-qt.sh`, journal qt-1):
  - `tools/build-webkit.sh` (to be written) downloads the release once into `host-tools/`, checks its hash, unpacks it into the build directory, and applies `ports/webkit/webkit-taaj.patch`.
  - The host's CMake (4.2; 3.20 at least) runs with Ninja, which 2.53.91 made required and which `ports/ninja` builds.
  - A toolchain file cross-compiles: `CMAKE_SYSTEM_NAME TheTaaJ`, clang, ld.lld with libc++.a and libc.a.
  - The options are `-DPORT=WPE -DCMAKE_BUILD_TYPE=Release` and the switches below.
  - Static linking is not WPE's default (`WebKitCommon.cmake`: `WebKit_LIBRARY_TYPE SHARED`), so the script sets it to STATIC. WTF, JSC and WebCore are already object libraries.
  - The C++ is C++23 and needs clang 19 or newer (`OptionsCommon.cmake`, `WebKitCompilerFlags.cmake`). TheTaaJ's LLVM 23 and libc++ meet that.
- **Host tools.**
  - Present on the build machine: Perl with `JSON::PP`, Python 3, gperf, bison, `glib-compile-resources`, `glib-mkenums`.
  - **Missing:**
    - **Ruby**, for JavaScriptCore's offline assembler (`offlineasm` writes the LLInt interpreter's assembly);
    - **unifdef** (`USE_SYSTEM_UNIFDEF` is ON for WPE, and the bundled copy would be built for the target, not the host);
    - **Meson**, for GLib, libsoup, HarfBuzz, Fontconfig, libxkbcommon, libepoxy and libpsl. Mesa's script fetches its own; it is not on the PATH;
    - **autoconf/automake**, for the autotools ports (libgcrypt, libgpg-error, libtasn1, libffi, ICU). Their `config.sub` must accept TheTaaJ's triple.

  Decision 7 covers installing them.

**Build switches** (names from `Source/cmake/OptionsWPE.cmake`, `WebKitFeatures.cmake`, `GStreamerDefinitions.cmake`):

| Off, for now | Why |
|---|---|
| `ENABLE_WPE_LEGACY_API`, `ENABLE_WPE_PLATFORM_WAYLAND`, `ENABLE_WPE_PLATFORM_DRM`, `USE_GBM`, `USE_LIBDRM`, `ENABLE_GPU_PROCESS` | There is no libwpe, Wayland, KMS, libinput or udev: a TheTaaJ WPEPlatform takes their place. There is no GPU process until GL |
| **`USE_GSTREAMER`**, `ENABLE_VIDEO`, `ENABLE_WEB_AUDIO`, `ENABLE_MEDIA_SOURCE`, `ENABLE_MEDIA_STREAM`, `ENABLE_MEDIA_RECORDER`, `ENABLE_WEB_CODECS`, `ENABLE_ENCRYPTED_MEDIA`, `ENABLE_WEB_RTC` | `USE_GSTREAMER` defaults ON, and with it `GStreamerChecks.cmake` requires GStreamer even when video is off. Video is the row's last step, and a decision of its own |
| `ENABLE_WEBGL`, `ENABLE_WEBGPU`, `USE_VULKAN`, `ENABLE_WEBXR` | ANGLE, EGL, a GPU (phase 8) |
| `ENABLE_JIT`, `ENABLE_DFG_JIT`, `ENABLE_FTL_JIT`, `ENABLE_WEBASSEMBLY`, `ENABLE_YARR_JIT`; the CSS selector JIT follows `ENABLE(JIT)` | §4: no executable memory is ever made |
| **`ENABLE_SAMPLING_PROFILER`** | It defaults ON on x86-64 and ARM64 whatever the JIT is, and it reads a stopped thread's program counter from `mcontext` (`SamplingProfiler.cpp`, `MachineContext.h`). TheTaaJ has no `<ucontext.h>` yet |
| `USE_ATK`, `ENABLE_SPEECH_SYNTHESIS` (Flite), `ENABLE_SPELLCHECK` (Enchant), `USE_LIBHYPHEN`, `USE_LCMS`, `USE_AVIF`, `USE_JPEGXL`, `ENABLE_GAMEPAD` | Libraries not ported. Each can come back as a port of its own |
| `ENABLE_JOURNALD_LOG`, `USE_LIBBACKTRACE`, `USE_SYSPROF_CAPTURE`, `ENABLE_BUBBLEWRAP_SANDBOX` (off by itself off Linux), `ENABLE_REMOTE_INSPECTOR` | These are Linux facilities, or a debugging port into the Web process. Capabilities are the sandbox (§3) |
| `ENABLE_INTROSPECTION`, `ENABLE_DOCUMENTATION`, `ENABLE_WEBDRIVER`, `ENABLE_MINIBROWSER`, `ENABLE_WPE_QT_API`, `ENABLE_XSLT` (off for good: §9, decision 9) | Build tools, or not needed for a first browser |

| On | Notes |
|---|---|
| `ENABLE_WPE_PLATFORM`, with `ENABLE_WPE_PLATFORM_HEADLESS` for tests | The TheTaaJ platform goes in `WPEPlatform/wpe/taaj/` |
| `USE_SKIA` | CPU painting (§5) |
| `USE_WOFF2` through FreeType | FreeType 2.10.2 or newer, built with brotli, reads WOFF2 itself (`WOFF2Checks.cmake`). Then no libwoff2 is needed |
| The allocator | Decision 9: libpas with Gigacage (WebKit's hardened heap on Linux) needs a TheTaaJ port and a kernel change. The bundled mimalloc, or the system's malloc, is weaker |

`USE_ATSPI` is forced on, and the Web process then looks for an accessibility bus over D-Bus (`WebProcessGLib.cpp`). Phase 4 checks that it stays idle when no bus address is set.

## 2. Dependencies

These are what the release requires: the `find_package(... REQUIRED)` calls in `OptionsWPE.cmake` and `Source/ThirdParty/skia/CMakeLists.txt`, with the switches above. **Ported today:** zlib and expat (`ports/`). Qt bundles FreeType, HarfBuzz, libpng and PCRE2 inside its own tree; none of those copies is a library other programs can use. Everything else is new.

The sizes are packed source releases **(estimate, checked when each is ported)**. The libc column lists what TheTaaJ's libc must give, beyond what Qt, CPython and LLVM already use.

| Dependency | Needed? | Ported? | Size | Licence | libc needs and notes |
|---|---|---|---|---|---|
| **GLib** ≥ 2.70 (glib, gobject, gio, gmodule, gthread) | required | no | ~5.5 MB | LGPL 2.1+ | <ul><li>pthreads, poll, pipes (no eventfd needed), iconv (libc's covers the UTF and ISO 8859 sets), getaddrinfo from threads; nls off, though GLib may still want an intl library (its proxy-libintl subproject, or a libc stub: checked in phase 1).</li><li>**Gaps** (from memory of GLib's source; checked in phase 1): no `res_query`/`dn_expand` for gio's threaded resolver's SRV and MX lookups, and no mount table for `gunixmounts.c`, which stops with `#error` on an unknown OS.</li><li>Each needs a TheTaaJ arm in GLib, or the call added to libc.</li></ul> |
| PCRE2 ≥ 10.32 | for GLib | no (only Qt's copy) | ~2 MB | BSD-3 | its JIT off |
| libffi | for GObject | no | ~1.4 MB | MIT | `ffi_call` only. GObject's generic marshaller makes no closures, so no executable memory is needed |
| **libsoup 3** | required (the Network process) | no | ~1.6 MB | LGPL 2.1+ | sockets through GIO. Needs nghttp2, libpsl, SQLite and brotli |
| nghttp2 | for libsoup | no | ~1.6 MB | MIT | HTTP/2 also needs ALPN |
| libpsl | for libsoup | no | ~1 MB | MIT | the public-suffix list built in, without libidn2. It gives cookies the check the `cookies` crate lacks |
| **TLS for GIO** | required (libsoup's HTTPS) | **no** | ~2-3k lines (estimate) or a port | ours, or LGPL/GPL | decision 2: our backend over `taaj/tls.h`, or glib-networking with GnuTLS or OpenSSL |
| **ICU** ≥ 70.1 (uc, i18n, data) | required | no | ~25 MB source, ~30 MB data | Unicode-3.0 | C++. Its build needs a host ICU for its tools. Its data is cut later with ICU's filter (estimate ~12 MB). §6 covers how three programs avoid three copies of it |
| HarfBuzz ≥ 2.7.4 with ICU | required | no (only Qt's copy) | ~18 MB, mostly tests | MIT | - |
| FreeType ≥ 2.10.2 | required | no (only Qt's copy) | ~2.6 MB | FTL or GPL 2 | with brotli (WOFF2), zlib, libpng |
| Fontconfig ≥ 2.13 | required (Skia, WebCore) | no | ~1.4 MB | MIT-style | expat (ported), FreeType. Its configuration names `/fonts`, `/fonts/sans`, `/fonts/serif`; its cache is made at build time and read-only on the disk |
| libxml2 ≥ 2.9.13 | required | no | ~2.4 MB | MIT | built minimal: no HTTP, FTP, Python, legacy API, or catalogs unless WebKit needs them (§9, decision 9) |
| libxslt | for `ENABLE_XSLT` | not ported | ~1.6 MB | MIT | not needed: XSLT is off (§9, decision 9) |
| SQLite 3 | required (storage, libsoup) | no (CPython builds in its own copy) | ~2.7 MB | public domain | `fcntl` locks. WebKit opens its databases in WAL mode (`SQLiteDatabase.cpp`), whose `-shm` file is a writable `MAP_SHARED` mapping. libc keeps such a mapping coherent only for files on the system disk (`sys/mman.h`), so the profile must live there; one process uses it |
| libjpeg-turbo | required | no | ~2.3 MB | IJG, BSD-3, zlib | plain C first, NASM SIMD later |
| libpng | required | no (only Qt's copy) | ~1 MB | libpng | - |
| libwebp (demux, mux) | required | no | ~4 MB | BSD-3 | - |
| zlib | required | **yes** | - | zlib | - |
| brotli | required for WOFF2 through FreeType, and `br` encoding | no | ~0.5 MB | MIT | - |
| **libgcrypt** ≥ 1.7, with libgpg-error | required (`USE_GCRYPT TRUE`: hashes, WebCrypto) | no | ~4 + 1 MB | LGPL 2.1+ | assembly off first. libgpg-error's cross build needs a lock-object header for TheTaaJ. Entropy comes from `getentropy` |
| libtasn1 | required (WebCrypto key formats) | no | ~1.8 MB | LGPL 2.1+ | - |
| libepoxy ≥ 1.5.4 | required at build time (`USE_LIBEPOXY TRUE`) | no | ~0.3 MB | MIT | opens libEGL with dlopen at the first GL call. §5 keeps the CPU path free of GL calls |
| libxkbcommon ≥ 0.4 | required (WPEPlatform's keymap) | no | ~0.8 MB | MIT | linked, but the TheTaaJ platform gives its own `WPEKeymap` from the display's Linux key codes (the Qt plugin's `taajlogic.cpp` logic). No keyboard data is needed at run time |
| Skia, mimalloc, xdgmime, pdf.js | bundled | in the release | - | BSD-3, MIT, AFL/LGPL, Apache-2.0 | xdgmime's MIME database (shared-mime-info) is not on the disk. Types come from the HTTP answer and the file name's extension until it is |
| libwpe, wpebackend-fdo | **not needed** | - | - | - | `ENABLE_WPE_LEGACY_API=OFF` |
| GStreamer, ATK, libdrm, GBM, Wayland, libinput, udev, libmanette, Enchant, Flite, libhyphen, LCMS2, libavif, libjxl, journald, libseccomp, OpenXR, ANGLE | **not needed** with the switches above | - | - | - | each is a later port if its feature is wanted |

**Twenty-one new ports**, counting PCRE2, libffi and libgpg-error, plus the TLS backend. ICU, GLib and libgcrypt are the slow ones, because they need host-side tools for a cross build. Each port gets `ports/NAME/UPSTREAM` (release, hash, licence, what was patched), as `ports/qt` has. Each also gets a small program booted on TheTaaJ before WebKit uses it.

**What WebKit itself needs of libc and the kernel**, sized honestly:

| Gap | Who needs it | Size |
|---|---|---|
| **Descriptors over a socket pair (SCM_RIGHTS).** libc refuses them today (`sys/socket.h`; unix-named-1's journal: a descriptor is more than its handle) | WebKit's IPC: every shared-memory handle and every new connection (`Platform/IPC/glib/ConnectionGLib.cpp` on WPE, `sendmsg`/`recvmsg` on `SOCK_SEQPACKET` pairs through GLib) | **M (estimate 1-2 weeks).** libc sends each descriptor's kind and state beside its handle, for shared memory, socket-pair ends, pipes and read-only files. WebKit may attach up to 253 descriptors to one message, but a channel message carries 8 handles (`abi::MESSAGE_HANDLES_MAX`). §10 counts what WebKit really sends and how the rest still arrives. It helps CPython too (30 test_socket failures). `sys/socket.h`'s comments, stale about pairs, are corrected with it |
| **Handing a socket to a child.** `posix_spawn` drops sockets and shared memory from the child's table (`libc/src/spawn.rs`: "sockets, which cannot be handed on yet") | the process launcher (the IPC end, by `adddup2`) | **S-M**: uses the same descriptor transfer as SCM_RIGHTS |
| **Anonymous shared memory**: `shm_open(SHM_ANON)` or `memfd_create`. `shm_open` asks the file service today, and a Web process has no files | `WebCore/platform/unix/SharedMemoryUnix.cpp` (memfd if Linux's header is there, else SHM_ANON or a named object) | **S**: a memory object of the process's own, with `ftruncate` and `mmap(MAP_SHARED)`. A read-only handle (`Protection::ReadOnly`) needs a WebKit change as well: `createHandle` ignores the protection today and `dup`s (WebKit bug 131542). It also needs a libc call that makes a READ-only descriptor from a writable one. Worth doing: the receiver then cannot write it at all |
| **`MAP_FIXED`**: libc refuses it (EINVAL, `sys/mman.h`) | WTF's guard pages and decommit (`OSAllocatorPOSIX.cpp`); bmalloc's `vmZeroAndPurge`; libpas's zero-fill off Linux (`pas_page_malloc.c`) | **S-M.** Where libc's `MADV_DONTNEED` already gives zeros, a `TAAJ` arm takes Linux's path. What is left is `MAP_FIXED` over a range the process already reserved. munmap of part of a reservation keeps the address space reserved (journal 102), and the allocators trim that way |
| **libpas and Gigacage on TheTaaJ** | `bmalloc/bmalloc/BPlatform.h`: libpas only on Darwin, Windows, Linux x86-64/ARM64 and PlayStation, and otherwise `#error`. Gigacage only on Darwin and Linux | **M** (decision 9). `BOS(TAAJ)` and libpas's `PAS_OS` arms are needed. Gigacage's primitive cage is 64 GiB aligned to 64 GiB, which one 128 GiB `mmap` provides (`Gigacage.h`, `VMAllocate.h`). That is over `RESERVE_MAX` (64 GiB, `abi`), and off Linux a failure is a crash (`GIGACAGE_ALLOCATION_CAN_FAIL` 0). Its trimming also leaves the whole reservation behind (above) |
| A process launcher | `UIProcess/Launcher/glib/ProcessLauncherGLib.cpp` (GSubprocess: GLib's posix_spawn where it can, fork otherwise) | **S**: `ProcessLauncherTaaj.cpp`, with posix_spawn, `adddup2` for the IPC end and the manifest's names (§3) |
| Thread suspension for the garbage collector | `WTF/wtf/posix/ThreadingPOSIX.cpp`: `pthread_kill`, then a handler that `sem_post`s and `sigsuspend`s | **present**. Without `HAVE(MACHINE_CONTEXT)`, WTF scans a stopped thread from its handler's stack pointer. That is sound because the kernel writes the thread's registers onto the program's own stack (`kernel64/src/signals.rs`). **To measure:** its cost, since the GC suspends often |
| `<ucontext.h>` with `mcontext_t` | the sampling profiler (off), signal-based VM traps and WebAssembly's fast memory (JIT phase) | **S-M, later** |
| `pthread_setname_np`, `sysconf(_SC_PHYS_PAGES)`, `CLOCK_THREAD_CPUTIME_ID`, a RAM size and memory-pressure source (WTF reads `/proc` on Linux) | WTF | **S** each |
| `OS(TAAJ)` | `WTF/wtf/PlatformOS.h` sets `OS(UNIX)` from `__unix__` and stops nothing. The real stops are bmalloc's and the `OS(LINUX)` paths. `ENABLE_DFG_JIT` lists its OSes (phase 7) | **S**, plus the arms in this table |
| `timerfd`, `eventfd`, `epoll`, inotify | optional: `HAVE(TIMERFD)` is a configure check, and IPC's eventfd semaphore is used only by stream connections (the GPU process, off) | **none needed** |

## 3. Processes and capabilities

WebKit runs separate processes. On TheTaaJ each is a program with its own manifest. A program started with `posix_spawn` gets the names its manifest says, **cut to the names its starter holds** (`docs/app-guide.md`, `libc/src/spawn.rs`). So the sandbox is the ordinary way programs start, with no seccomp or bubblewrap. The starter must hold every name it hands on.

| WebKit process | TheTaaJ program | Its names (manifest) | It has no |
|---|---|---|---|
| UI process: the window, tabs, address bar; WebKit's UI half and the TheTaaJ WPEPlatform | `webview` (name to choose), a package | `uses windows`; the right to start programs (posix_spawn's, as `docs/c-programs.md` says); its profile directory; read-only `/fonts` and its package's data, which it hands on; and `net`, either used or only carried for the Network process (decision 5) | other users' files; and, with decision 5's carry, any way to open a connection itself |
| Network process: HTTP(S), cookies, cache, storage, downloads | `WPENetworkProcess` | `uses net`; the profile directory as its whole tree (posix_spawn's Root action); `/etc/tls` read-only | windows, the rest of the files |
| Web process: HTML, CSS, JavaScript, layout, painting; images and fonts decoded here, by C libraries | `WPEWebProcess`; one per top-level site | read-only `/fonts` and its package's data only; later `uses jit` (§4) | **net, windows, devices, any writable file** |

- **What one Web process holds.** WebKit's process swap on navigation gives each top-level site its own Web process. **Cross-origin iframes still share their parent's process.** Site isolation, which separates them, is `SiteIsolationEnabled`, still `status: unstable` and off in 2.54 (`UnifiedWebPreferences.yaml`). The sandbox therefore confines a page, not each origin inside it. Site isolation is turned on when WebKit marks it stable.
- **IPC.**
  1. The UI process makes a `socketpair(AF_UNIX, SOCK_SEQPACKET)`, as WebKit does on Linux (`IPC::createPlatformConnection`).
  2. It hands one end to the child with `posix_spawn_file_actions_adddup2` and passes its number in argv, as WebKit's launcher does. That needs the spawn gap above fixed.
  3. On TheTaaJ a SEQPACKET pair is one channel (`libc/src/sockets.rs`): each write is one message, at most 16383 bytes. WebKit sends any body larger than 4096 bytes out of line in shared memory (`messageMaxSize`), so its messages fit.
  4. Descriptors travel by SCM_RIGHTS (§2).

  The Web process reaches the network and storage only through the Network process, which is WebKit's design and needs no change.
- **Pixels to the window.** With hardware acceleration off:
  1. The Web process paints with Skia into shared memory (`ShareableBitmap`). It sends the handle once (`AcceleratedBackingStore::DidCreateSHMBuffer`), then each frame with its damage.
  2. The UI process wraps the buffer as a `WPEBufferSHM` and gives it to the platform's `WPEView`.
  3. The view copies the damaged rectangles into the `taaj_window`'s pixels. Those pixels are a memory object the program made, which the display maps read-only (K229's note).
  4. The view presents with `taaj_window_present`. When the display answers SHOWN, it releases the buffer and ends the frame, which is the Qt plugin's frame pacing.

  Painting straight into the window's memory comes later, as a measured optimisation.
- **Input.** The window's events become `WPEEvent`s:
  - keys, through the platform's own `WPEKeymap` (Linux key code plus the KEY text, paired as in the Qt plugin);
  - pointer, wheel, focus and close;
  - the display's copy and paste, through `WPEClipboard`;
  - `<select>` lists, drawn by WebKit inside the view (2.53.90's built-in popup menu), so a first browser needs nothing from K233.
- **Scale (K232).** Programs do not know the screen's scale today; the display enlarges windows. Once the window protocol tells a window its scale, it becomes the `WPEScreen`'s, and WebKit paints at that device scale.
- **Downloads** go to the profile's downloads directory. The UI then offers the display's file chooser (`taaj_window_choose`, which gives a descriptor for the one file picked) to keep the file elsewhere. No process writes to a path a page names.

## 4. JavaScriptCore

**First: LLInt, with no executable memory ever made.** On x86-64 and AArch64, `ENABLE_JIT=OFF` leaves `ENABLE_C_LOOP` off (`WTF/wtf/PlatformEnable.h`). JSC then runs on **LLInt**, its interpreter written in offlineasm and assembled at build time into ordinary code in `.text`.

- The macro assembler is still compiled in (`ENABLE_ASSEMBLER` is forced on when CLoop is off). The executable allocator is not (`ExecutableAllocator.cpp` is `#if ENABLE(JIT)`), so no page is ever written and then run.
- The loader's W^X holds as for every program, and the Web process needs no `uses jit`.
- Regular expressions run on Yarr's interpreter.
- CLoop, the portable C++ interpreter, is slower, and neither CPU needs it.
- LLInt is several times slower than the JITs on heavy scripts and adequate for most pages. Phase 3 measures it.

**Then the JIT. JSC's JIT cannot run under the user's one-way rule**, so the JIT phase needs a decision first (decision 1). What JSC needs, from `JavaScriptCore/jit/ExecutableAllocator.cpp`:

- **One pool, reserved up front:** 1 GiB on x86-64, 512 MiB on AArch64 with jump islands. Code is allocated in it, freed, and its memory reused.
- **Code is written after it has run.** Inline caches are repatched while the code is live, often from the concurrent compiler threads. Calls are linked, and jumps replaced on deoptimisation and OSR. All of it goes through `performJITMemcpy`. jit-1's handle makes a page code once and **never writable again** (`CodeStaysCode`); jit-1's journal already says V8 and SpiderMonkey would need "their W^X mode with fresh pages", and JSC has no such mode.
- **What JSC does on each platform:**
  - **Linux:** the pool is mapped readable, writable and executable (`EXECUTABLE_POOL_WRITABLE`): plain W+X.
  - **`ENABLE_MPROTECT_RX_TO_RWX`:** pages flip between RX and RWX around each write, so they are W+X for a moment.
  - **Apple's fast JIT permissions** (APRR, `threadSelfRestrict`): a per-thread CPU register hides write or execute, but the page tables stay W+X. x86's protection keys cannot forbid execution, and paging.rs refuses W+X entries on every format.
  - **`ENABLE_SEPARATED_WX_HEAP`:** the same memory mapped twice, RX in public and RW at a secret address, written through a small "JIT write thunk". **It exists only on Apple's systems** (`PlatformEnableCocoa.h`; `mach_vm_remap` in `ExecutableAllocator.cpp`). It is jit-1's option B, which the user did not choose.
- **The options for TheTaaJ** (decision 1):
  - **(a) The interpreter only, for good.** The strongest rule.
  - **(b) Code written by the kernel.** `performJITMemcpy` becomes a call, taking the jit handle, that copies the bytes into the RX pages through the kernel's direct map. The kernel cleans the instruction caches as jit-1 already does and checks that the range lies in the process's code pool.
    - **What it keeps:** no mapping in the process is ever writable, and no alias of the code exists ("never W+X").
    - **What it gives up:** "one way". Code changes after it first ran.
    - **How strong it is:** weaker than it sounds. A Web process taken over can call it with any bytes, through the same call by ROP, or by corrupting the assembler's buffer before the copy. In practice it is close to a write-to-code primitive behind one system call. Apple adds signed assembler buffers and the JIT cage for this reason (`PlatformEnable.h`: `JIT_SIGN_ASSEMBLER_BUFFER`); TheTaaJ would have neither at first.
    - **Its cost:** a system call per patch, and inline caches patch constantly. It is measured on the Baseline JIT before anything else.
  - **(c) A dual-mapped heap, like Apple's.** It needs new JSC code for TheTaaJ, and a kernel way to map one memory object both RX and RW. jit-1 rules that out ("reserved memory is never shared or aliased"). A read/write bug in the Web process can find the RW view. Not recommended.
  - **(d) Change JSC never to patch code.** This rewrites its inline caches and allocator, with no upstream to follow. Not recommended.

  **Recommended: (a) now.** (b) only after LLInt is measured and if JavaScript speed is wanted, Baseline JIT first, knowing its limit as above. FTL uses JSC's own B3, not LLVM. WebAssembly can come first on its interpreter (IPInt) with explicit bounds checks, with no JIT.

## 5. Graphics

- **First: the CPU.** Skia paints tiles on worker threads (`WEBKIT_SKIA_CPU_PAINTING_THREADS`). With `WebKitSettings:hardware-acceleration-policy` NEVER, the Web process paints non-composited into shared memory (§3).
- **One WebKit change is needed for this.** The WPE Web process creates an EGL display at start whatever it paints with, and crashes without one (`WebProcess::initializePlatformDisplayIfNeeded` in `WebProcess/glib/WebProcessGLib.cpp`: "Could not create EGL display ... Aborting").
  - The patch lets it run with no EGL display when acceleration is off.
  - It must audit every `PlatformDisplay::sharedDisplay()` reached in the Web process: 30 call sites under `Source/WebKit/WebProcess` and 81 under `Source/WebCore` (canvas, ImageBuffer, TextureMapper, Skia's GPU path). Most are behind acceleration checks, but not all are known to be.
  - A boot test runs with no libEGL in the program: libepoxy aborts at any GL call, so a missed path shows. **This is phase 4's largest unknown.**
  - The other way, Mesa's EGL with softpipe, is decision 4.
- **Later: GL** (phase 8) through K230, which first needs Mesa's EGL platform for TheTaaJ on a current Mesa release (`docs/gl.md`; the port is 25.0.7 with OSMesa today). Then come composited mode (TextureMapper), WebGL through ANGLE, and on virgl (K229's per-program contexts) the GPU process. llvmpipe needs the jit handle in the process that runs it; softpipe does not.

## 6. Shared libraries, sizes and memory

- **Everything can link statically.** libWebKit is linked into three static programs instead of one `libWPEWebKit-2.0.so`, as Qt is (journal qt-1). The row's order puts K216's shared libraries first ("solid before"). Static first departs from that, and decision 3 asks.
- **Sizes (estimate):**
  - Stripped: Web process ~80-100 MB, Network process ~50-70 MB, UI program ~60-80 MB, so ~200-250 MB on disk.
  - ICU's data is ~34 MB in full and 28 MB as built (every locale kept, decision 11). Linked into each program it would be three copies. It is better as one file in the package, opened read-only and mapped (`udata_setCommonData` from a mapping), with ICU's data and time zone directories set empty first and file access off (`UDATA_NO_FILES`), so that nothing in the environment adds data (`ports/icu/UPSTREAM`).
  - With a shared `libWPEWebKit.so` (K216: imaged links ahead of time; `libc++.so` exists) the total is ~100 MB once, plus three small programs.
- **Memory (estimate):** ~60-150 MB for a Web process with an ordinary page, ~30-50 MB for the Network process. Read-only code pages are shared between processes of one program file (J29), so the many Web processes share their code.
- **Licence.** Parts of WebCore and JSC are LGPL 2.1, and so are GLib, libsoup, libgcrypt and libtasn1. Linked statically, a shipped browser must come with its objects or source for relinking, as `ports/qt/UPSTREAM` says for Qt. A shared WebKit makes this simpler.
- **Build cost (estimate):**
  - WebCore, WebKit and JSC list ~7,800 sources in their `Sources.txt`. Unified builds join them into ~2,500-3,000 compiler runs.
  - Skia's ~1,200 sources and the generated bindings come on top.
  - So **~30-40 CPU-hours, ~15-20 hours for a clean build at the standing `-j2`**, with ~2-3 GB of memory per job and a build tree of ~15 GB.
  - The tree is on the Linux disk, whose image is itself on C:, so it counts against C:'s free space. It is removed after each finished build, as the machine rules ask.

## 7. Phases, milestones, risks

The estimates are working days of one lane at this project's pace **(estimate)**. The clean-build hours above come on top, and at `-j2` they set the calendar more than the coding does.

| Phase | What | Done when | Estimate |
|---|---|---|---|
| 0 | This note | reviewed; the user's decisions taken | done |
| 1 | The 21 ports, static for x86-64, each with a boot test; host tools in place | every library links into a test program that runs on TheTaaJ | 8-12 days |
| 2 | libc and kernel: the kernel's `memory_info` query first (a received shared memory object must be plain memory, §10: on the critical path), SCM_RIGHTS, sockets through posix_spawn, SHM_ANON with read-only handles, `MAP_FIXED` within a reservation, the small WTF arms; TLS for GIO (decision 2) | host tests and a boot test that passes a shared-memory descriptor and a socket between two programs; GIO fetches an HTTPS page on TheTaaJ | 10-15 days, partly alongside 1 |
| 3 | JavaScriptCore alone: `OS(TAAJ)`, the allocator (decision 9), the `jsc` shell on LLInt (design: `docs/design/jsc.md`) | `jsc` runs a part of JSC's tests and of test262 in a boot; GC thread suspension stressed; LLInt's speed measured against Linux | 4-8 days |
| 4 | WebKit whole: the WPEPlatform `taaj` (headless first), `ProcessLauncherTaaj`, the no-EGL patch, three manifests | a boot test: a local page loaded, three processes with their names, the frame's pixels checked; a Web process refused files and the network | 10-15 days |
| 5 | The browser in a window: address bar, back and forward, keys, pointer, wheel, clipboard, HTTPS, downloads | `webview` shows real sites under QEMU (M8's "a web page with images"); a boot test drives it | 5-8 days |
| 6 | AArch64 | phases 4 and 5's tests on `aarch64` | 3-5 days |
| 7 | The JIT, as decision 1 says | the Baseline JIT under the chosen rule; JS benchmarks against LLInt | 5-15 days, by option |
| 8 | GL: Mesa EGL, composited mode, WebGL, then the GPU process on virgl | WebGL samples draw; scrolling on the GPU | after K230's EGL step; 10-20 days |
| 9 | Video and audio | a separate decision (GStreamer, or the system's own decoders) | not estimated |

About eight to twelve weeks to phase 5 on x86-64 **(estimate)**, most of it libc, the allocator and the EGL patch rather than WebKit's own code.

**Risks**, each checked as early as its phase allows:

1. **Build time.** Each clean build is most of a day at `-j2`. ccache helps, and so does building only `jsc` until phase 4 (decision 6).
2. **The allocator** (decision 9). Gigacage's 128 GiB reservation against `RESERVE_MAX`, and libpas's use of `MAP_FIXED` and partial unmapping. Phase 3 finds out first.
3. **The no-EGL patch** reaches further than its call sites suggest; compositing can be forced by some page features. The fallback is Mesa EGL with softpipe (decision 4).
4. **GC thread suspension through libc's signals** may be slow or racy. Phase 3's JSC tests stress it.
5. **SCM_RIGHTS and descriptor handover** change the descriptor table every program uses. They get their own review and the whole test suite.
6. **The patch's size**, and rebasing it every six months. It stays small and in `TAAJ` arms, and what is general is offered upstream.
7. **Security fixes.** A browser engine gets several a month, and a point release must reach TheTaaJ in days. The build script makes the move one line: a version and a hash.

## 8. Decisions for the user

1. **The JIT** (§4). JSC cannot run under "one way, never W+X". The options:
   - (a) the interpreter only;
   - (b) code written by the kernel behind the jit handle: never W+X, but not one way, and in practice close to a write-to-code primitive for a compromised Web process;
   - (c) a dual-mapped heap: new kernel and JSC code, against jit-1's rule;
   - (d) rewriting JSC.

   **Recommended: (a) now.** Decide on (b) after LLInt is measured.
2. **TLS in the Network process.**
   - Our own GIO backend over `taaj/tls.h` gives one TLS stack and one root store. But `tls` speaks **TLS 1.3 only** today (`taaj/tls.h`), so sites that offer only 1.2 would fail until 1.2 is added. It also needs ALPN and the peer's chain.
   - `tls.h` has no call that skips the certificate check. So WebKit's "accept this certificate for this host" exception (`webkit_web_context_allow_tls_certificate_for_host`) cannot work: a refused certificate is an error page with no way past it, as in NetSurf.
   - The other way is glib-networking with GnuTLS or OpenSSL: TLS 1.2, exceptions possible, and a third TLS library to keep patched.

   **Recommended: ours, with TLS 1.2 added to `tls` first, and no certificate exceptions** (the user to confirm this last part).
3. **Static or shared.** The row says "K216's shared libraries solid before". **Recommended: static first, as Qt is**, so phases 1-5 do not wait on imaged linking a library with hundreds of thousands of relocations. Shared once phase 5 works. The alternative is shared from the start, as the row reads.
4. **Graphics in phase 4.** **Recommended: patch WebKit to run with no EGL on the CPU path.** This is the larger unknown, but it depends on nothing. The other way is to wait for Mesa's EGL platform (K230's next step) and use softpipe.
5. **The network right.** **Recommended: the UI process only carries `net`** for the Network process, so the process with the window and the profile cannot open connections itself.
   - This is not a small change. `carries` is build-code's alone today, an init-mediated path where init checks the program it starts (k261-cargo-1, -2). It took three security reviews.
   - `net` would need the same mechanism and the same review.
   - The simpler way is the UI process `uses net`.
6. **Build parallelism.** At `-j2` a clean build takes ~15-20 hours. **Recommended: `-j4` for WebKit builds when no test run is going**, under a memory cap (`systemd-run MemoryMax`). At ~3 GB a job of 19 GB that leaves room for the link and WSL. `-j6` would not, and this machine has been lost to OOM before.
7. **Host tools.** The user installs Ruby, unifdef, Meson and autoconf/automake (`sudo apt install ruby unifdef meson autoconf automake`). MaK-WSL's machine needs the same to test.
8. **NetSurf stays** as the small browser with no JavaScript. **Recommended: yes**, for small disks and the system's own pages.
9. **The allocator.**
   - (a) **libpas with Gigacage, WebKit's hardened Linux heap.** It needs TheTaaJ arms in bmalloc/libpas, `MAP_FIXED` within reservations, and a kernel change: reservations of 128 GiB, or a reservation that is aligned in the first place.
   - (b) libpas without Gigacage.
   - (c) the bundled mimalloc, which WebKit uses where libpas is unsupported.
   - (d) the system's malloc.

   (b) to (d) give up hardening that Linux builds have. **Recommended: (a)**, the only one with no security trade-off, built in phase 3. The kernel's reservation limit is kernel memory, this lane's (K175).

## 9. Decided (2026-12-31)

The user's decisions:

1. **The JIT: (a), the LLInt interpreter only.** The choice is taken again after LLInt is measured (phase 3).
   **Measured (2027-01-01, docs/design/jsc.md section 9):** TheTaaJ's LLInt under KVM takes 1.06 to 1.09 times the host Linux jsc's time built with the same options (SunSpider 1.0.2 227 against 211 ms, V8 v6 1.7 against 1.56 s, LongSpider 57.1 against 54.0 s). The interpreter itself costs what it costs on Linux; what a JIT would gain is the same as on Linux, several times on heavy scripts. The decision stays the user's.
2. **TLS: our own GIO backend over `taaj/tls.h`.** TLS 1.2 and ALPN are added to `tls` first. **No certificate exceptions, ever**: a refused certificate is an error page with no way past it, and no API that skips the check is built or exposed.
3. **Builds:** WebKit builds may use `-j4` under a memory cap (MemoryMax about 12G), only while no QEMU or test run is going (no `qemu-system` process). Otherwise `-j2`.

Taken by the lane's coordinator, on this note's recommendations:

4. **Static first**; a shared `libWPEWebKit.so` once phase 5 works.
5. **The no-EGL patch** for the CPU path in phase 4.
6. **The UI program carries `net`** for the Network process alone, by the init-checked mechanism `carries build-code` uses, with a security review of its own.
7. **NetSurf stays** as the small browser with no JavaScript.
8. **The allocator: (a), libpas with Gigacage.** The kernel's reservation limit is raised (or an aligned reservation is offered) in a TheKernel commit on `webkit-1`, with kernel tests.

The user's decisions of 2026-12-31, on the library ports:

9. **libxml2 is ported, minimal; XSLT is not.** WebKit is built with `ENABLE_XSLT=OFF` and libxslt is not ported: XSLT is rarely used on the web and has a poor security record. libxml2 (a current stable release, at least WPE's 2.9.13) is built without HTTP, FTP, Python bindings or the legacy API, and without catalogs unless WebKit needs them.
10. **ICU comes before HarfBuzz**, so HarfBuzz is built with its ICU component, as `OptionsWPE.cmake` asks (`HarfBuzz COMPONENTS ICU`). The order is FreeType, ICU, HarfBuzz, libxml2, Fontconfig, then GLib and the rest.
11. **ICU keeps every locale.** Its data is one file of about 28 MB: all locales, with transliteration, character names, StringPrep, confusables and the optional break models (LSTM, the Japanese phrase model) left out, and the converters limited to the ones WebKit opens (`ports/icu/data-filter.json`). Web compatibility and `Intl` in every language matter more than the size.
12. **FreeType's VARC stays off** (variable composite glyphs, `TT_CONFIG_OPTION_VARC`), as the FreeType port has it, until the code has had a release or two of fuzzing.

On the library ports (2026-12-31), taken by the lane's coordinator except where marked as the user's:

13. **HarfBuzz is built without hb-ft**: WPE 2.54.6 draws text through Skia only (`PlatformWPE.cmake` takes `platform/Skia.cmake`, never `FreeType.cmake`), and Skia gives HarfBuzz its metrics through WebKit's own font functions. With FreeType's VARC off (decision 12), HarfBuzz's VARC is compiled out too (`HB_NO_VAR_COMPOSITES`). **AAT shaping (morx, kerx, ankr, trak) stays on** (the user's decision, 2026-12-31), as in upstream's and WebKit's Linux builds: fonts with only AAT tables keep their ligatures and kerning. Its tables are among the hostile test's targets (`ports/harfbuzz/UPSTREAM`).
14. **libxml2 has only push, output and threads** (with the tree SAX2 always brings): what `XMLDocumentParserLibxml2.cpp`, `XMLDocumentParserScope.cpp` and `XMLErrors.cpp` use with XSLT off. No HTML, XPath, XPointer, XInclude, ISO-8859-2 to -16 decoders, HTTP, FTP, catalogs, legacy API, iconv, ICU or zlib (`ports/libxml2/UPSTREAM`). Encrypted media on GStreamer (`InitDataRegistry.cpp`), off now, would need XPath if it is ever turned on.
15. **What a library port's own test covers.** A port's test proves the library is built right on TheTaaJ and is robust: upstream's test suites, known answers, identical results on x86_64 and aarch64, hostile input through the library's public API, threads, and checks that can actually fail. WebKit's own calling code (its font functions, its entity callbacks, its error handlers, its XHTML entity path, its subpixel path) is tested when WebKit itself is built and run: it goes on the integration test list below, which becomes WebKit's boot test. Port tests do not imitate WebKit further than they already do. Bugs found in WebKit's use of a library go on the patch list below, to be fixed in the WebKit port itself.

16. **PCRE2's JIT is never built, and libffi makes closures only through the jit handle** (taken by the lane's coordinator, 2026-12-31, under the user's JIT rule). GRegex runs on PCRE2's interpreter: on PCRE2_ERROR_JIT_BADOPTION, G_REGEX_OPTIMIZE falls back to it (`ports/pcre2/UPSTREAM`). libffi's closures need a trampoline made at run time. On TheTaaJ these are static trampolines, whose code page is copied in while writable and then made readable and executable once, through the jit handle, never writable again. A program not given jit gets no closures: ffi_closure_alloc returns NULL at the first try, with no fallback (`ports/libffi/UPSTREAM`).
    - **Only ffi_call is needed.** GObject's generic marshaller uses ffi_call alone. GLib's only closure maker is libgirepository, which WebKit neither links nor builds (introspection is off), and WebKit's own sources call nothing of libffi's. So no WebKit process holds jit for libffi.
    - **GRegex does not matter to WebKit.** WebKit's sources call no GRegex function: its regular expressions are Yarr's. PCRE2's DFA recursion depth (GLib's g_regex_match_all uses pcre2_dfa_match with no depth limit of its own) is therefore GLib's concern, not WebKit's; the PCRE2 journal section records it.
17. **Fontconfig's cache** (the coordinator, 2026-12-31): no cache is written at run time, and there is no per-user cache. A later step will have the image build make /fonts/fontconfig/cache, read-only at run time: it saves about 15 ms per Web process on x86_64. It is not done yet.
18. **GLib on TheTaaJ** (the lane's coordinator, 2027-01-01; `ports/glib/UPSTREAM`, `ports/glib/glib.patch`):
    - **DNS records are refused.** g_resolver_lookup_records (SRV, MX, TXT, NS, SOA), and so g_resolver_lookup_service, give G_IO_ERROR_NOT_SUPPORTED; GLib's configure does not look for arpa/nameser.h, resolv.h or res_query. Checked first: neither WebKit nor libsoup 3.8.2 starts a record lookup (WebKit's overriding and caching resolvers only pass the call on). A resolver in the C library is a follow-up only if something comes to need it.
    - **No mount table, and nothing made up.** gunixmounts.c's TheTaaJ case gives empty mount and mount-point lists, no fstab and no monitor events. A file system's size and room come from statvfs alone; where the C library cannot say (/tmp), the query is an error (G_IO_ERROR_NOT_SUPPORTED).
    - **File monitoring polls.** There is no backend: a file is polled (GPollFileMonitor), and a directory monitor is refused, as upstream does without a backend. WebKit watches files only, among them /etc/localtime in every process with a date cache, so "a GFileMonitor backend on TheTaaJ's watch service" is on the follow-ups (the journal's GLib section).
    - **GDBus is compiled, and no bus is ever reached.** WebKit cannot avoid it: WTF's TimeZoneGLib always asks for a timedate1 proxy on the system bus (and copes with none), and the portal, pacrunner, RealtimeKit, notification, geoclue, MPRIS, accessibility and logind callers all start from a bus. So every bus address (session, system, starter) is refused with G_IO_ERROR_NOT_SUPPORTED, and dbus-launch is never run. Each of those callers then takes its no-bus path, to be seen in WebKit's boot (the integration list).
    - **Nothing loaded at run time, nothing extra built.** No GIO module is ever loaded (no module directory read); GIO's built-in defaults stand (the base network monitor, the dummy proxy resolver, the D-Bus power monitor with no bus, no TLS backend, polling monitors). TLS for libsoup therefore needs glib-networking (or another GTlsBackend) linked in and registered by the program itself, not loaded: a follow-up for the libsoup port. No introspection (libgirepository, GLib's only libffi closure maker, is removed after the install), no documentation, no installed tests. No XDG data directories are added.
    - **Spawning by posix_spawn.** TheTaaJ has no fork, so GLib's fork path is replaced by its posix_spawn path, with the fork path's work done by file actions (the PATH search, the working directory, closing descriptors, reaping). A child_setup function is refused. WebKit's ProcessLauncherGLib (GSubprocessLauncher, inherited and taken descriptors) uses none.
    - **Zone files** are GLib's and the C library's alike: /share/zoneinfo.
19. **libgcrypt on TheTaaJ** (the lane's coordinator, 2027-01-01; `ports/libgcrypt/UPSTREAM`, `ports/libgcrypt/libgcrypt.patch`):
    - **Minimal:** AES; SHA-1, SHA-2 (and SHA-3, BLAKE2, which 1.12 cannot link without); HMAC; PBKDF2; RSA and ECC. What WebKit's Web Crypto calls, and nothing it does not, where configure allows (its KEM module and other curves are always built).
    - **getentropy is the only source of randomness:** no jitter entropy, no RDRAND, no /dev/random or /dev/urandom, no seed file; the build fails if another gatherer is linked.
    - **Secure memory never reaches swap:** the 16 KiB pool WebKit asks for is an anonymous mapping (reserved memory), and the patch maps the overflow pools too, where upstream takes them from the heap, which swap-default-1 lets swap. mlock is a no-op on TheTaaJ.
    - **The assembly stays** (AES-NI, SHA-NI, ARMv8 crypto and the rest): fixed code chosen by CPU features; nothing is generated.
    - **Every multiplication by a secret leaks least:** the patch sets GCRYECC_FLAG_LEAST_LEAK for gcry_pk_encrypt (WebKit's ECDH, its private key a non-secure MPI), gcry_mpi_ec_mul (its Ed25519 key-pair check) and q computed from d (every imported NIST key without q), which upstream leaves to a double-and-add that branches on the scalar's bits.
20. **libtasn1 on TheTaaJ** (the lane's coordinator, 2027-01-01; `ports/libtasn1/UPSTREAM`, `ports/libtasn1/libtasn1.patch`):
    - **The library alone:** no tools, no documentation; the release's grammar parser, never made again.
    - **Strict decoding is made stricter where it was wrong:** a length cut off, an identifier's last arc cut short, and an empty SEQUENCE missing what it must hold are refused (for upstream). What strict decoding takes though DER would not (long lengths, an extra leading INTEGER byte, set unused bits) is left as upstream has it and pinned by the test.
21. **libepoxy on TheTaaJ** (the lane's coordinator, 2027-01-01; `ports/libepoxy/UPSTREAM`, `ports/libepoxy/libepoxy.patch`):
    - **EGL only:** built with EGL, without GLX or X11. The EGL registry's `eglplatform.h` and `khrplatform.h` (one commit, checked) are installed with it, `eglplatform.h` with a TheTaaJ arm; Mesa's EGL for TheTaaJ (K230) is built with the same types.
    - **Only EGL and OpenGL ES libraries can ever load:** the patch names only libEGL.so.1, libGLESv1_CM.so.1 and libGLESv2.so.2, never a desktop OpenGL or GLX library (libGL, libOpenGL, libGLX). A desktop (EGL_OPENGL_API) context aborts with "TheTaaJ has none" at its first GL call, since glGetString, which every provider asks, would come from libGL; a call with EGL but no current context goes to OpenGL ES, never libGL. This matters once WebKit is shared (phase 5) and dlopen can load: then only Mesa's EGL and GLES libraries could.
    - **In the static programs (decision 4) nothing loads:** the C library refuses every named dlopen, so epoxy_has_egl() is false and any GL or EGL call aborts naming the library it could not open, which is §5's "a missed path shows".

22. **libxkbcommon and TheTaaJ's keymaps** (the lane's coordinator, 2027-01-01; `ports/libxkbcommon/UPSTREAM`, `ports/libxkbcommon/libxkbcommon.patch`, `input/src/xkb.rs`):
    - **The keymaps are made from TheTaaJ's own layouts**, input/src/lib.rs, one source of truth: input/src/xkb.rs writes each layout as a self-contained keymap (nothing included) and an answer file from a real Decoder for every key with every Shift, Caps Lock and AltGr combination; the input crate's tests and the port's boot test check the two agree, and any change to the crate makes them again. No xkeyboard-config is on the disk. What the Decoder does outside the keymap stays the platform's: dead keys' composition, Alt+Shift's switch to US (another keymap), and Ctrl or Alt giving the US key on layouts that are not Latin.
    - **Nothing is read but what the program gives:** the environment is never read, there are no default include paths, includes by absolute path, with %H, %S or %E, or with a ".." component are refused, a Compose file includes nothing and none is looked for by locale. An include path the program appends itself still works.

23. **libsoup on TheTaaJ** (the lane's coordinator, 2027-01-01; `ports/libsoup/UPSTREAM`, `ports/libsoup/libsoup.patch`):
    - **Built:** HTTP/1.1, HTTP/2 on nghttp2, cookies with the Public Suffix List, the cookie and HSTS databases on SQLite, gzip, deflate and Brotli decoding, WebSockets, NTLM built in. **Not built:** GSSAPI, NTLM's helper program (it would be started with g_spawn), zstd, sysprof. The library starts no program and reads no environment except upstream's two switches (SOUP_FORCE_HTTP1, SOUP_SERVER_HTTP2).
    - **HTTPS is GIO's TLS backend over taaj/tls.h** (decision 24). The port's own test reaches the HTTP/2 code through a test-only pass-through stream that answers ALPN "h2", registered by the test program alone, never by the library; libsoup over the real backend, HTTP/2 included, is tested by the backend's port (`ports/gio-taaj-tls`).
    - **Three limits patched:**
      - The client's SETTINGS carry SETTINGS_MAX_HEADER_LIST_SIZE 262144. HTTP/1's header block was already limited to 100 KiB.
      - A fatal HTTP/2 error fails the connection's requests. Upstream leaves them waiting for ever, with no read source left.
      - A Content-Encoding of more than 8 codings is not decoded. On the host, 16000 codings in one 96 KB header block cost 445 MB.
    - **One HTTP/2 bug patched:** a request cancelled before its headers while its server is quiet ends at once, its stream reset; upstream waited for the read timeout, which then failed the connection. A cancelled request still waiting for a stream slot is never sent (upstream sent it after the cancel).

24. **GIO's TLS backend on TheTaaJ** (the lane's coordinator, 2027-01-01; `ports/gio-taaj-tls`, `docs/design/gio-tls.md`):
    - **A static library, no GIO module.** `libgio-taaj-tls.a` over taaj/tls.h (TLS 1.3 and 1.2, ALPN), registered by `taaj_gio_tls_register ()` as GIO's "taaj" TLS backend at priority 100: each WebKit process calls it first (the integration list). Client connections only; a server connection, DTLS, a file database, client certificates and PKCS #11 are refused with an error.
    - **A refused certificate has no way past.** The check is inside taaj/tls.h's handshake; the backend never emits `accept-certificate` (the build checks that the library references no `g_signal_emit*` and holds no string naming the signal), so no handler - libsoup's or WebKit's per-host exception - ever runs, and `validation-flags` changes nothing. `database` NULL or `use-system-certdb` FALSE is an empty trust (everything refused); any database but the system's is refused (decision 2).
    - **`verify_chain` and certificate `verify` fail closed** (G_TLS_CERTIFICATE_GENERIC_ERROR): WebKit, libsoup and GLib were searched first, and nothing WebKit links calls them (GLib only when a PEM file of several certificates is loaded, which WebKit does under REMOTE_INSPECTOR alone, off here). So no libc call was added for them.
    - **A stream cut without close_notify is never a clean end:** G_TLS_ERROR_EOF, or G_IO_ERROR_PARTIAL_INPUT with `require-close-notify` FALSE (libsoup's setting).
    - **Certificates are DER and `issuer` only:** names, dates and key properties read NULL (WebKit reads the DER, `issuer` and `is_same`); `certificate-pem` round-trips exactly, as WebKit's isolatedCopy asserts.

### WebKit integration test list

To test when WebKit is built and run (from the library ports' reviews, 2026-12-31). Each is WebKit's own code, or a library path only WebKit's code reaches:

- **HarfBuzz, AAT through WebKit's font functions:** a trak font at two sizes (ptem), a morx font, a kerx/ankr font, on the bytes and table by table. The port test shapes these fonts by upstream's text-rendering tests and hostile changes; with WebKit's functions it is WebKit's path.
- **HarfBuzz, the subpixel path:** WebKit skips SkScalarRoundToInt when the font is subpixel. Whether WPE turns subpixel on (FontRenderOptions) decides which path is live; only WebKit can say.
- **HarfBuzz, font collections:** a .ttc at index 0, 1 and past its end, and a broken ttcf header, as Skia hands them to WebKit. The port test loads collections through upstream's shaping tests (--face-index); the indexes WebKit passes are Skia's.
- **HarfBuzz, tables outside the hostile test's 19** (hmtx, vmtx, loca, CFF, CFF2, MVAR, VORG, COLR, feat, ltag): HarfBuzz reads them for its own metrics, which WebKit's font functions replace, or for queries WebKit does not make; upstream's fuzzing corpus, run by the port test, reaches them.
- **HarfBuzz, a VARC font:** VARC is compiled out (every compile is checked for `HB_NO_VAR_COMPOSITES`); that its outlines and extents are ignored is a question for Skia's drawing, so WebKit's.
- **HarfBuzz, UTF-16 in every form** (upstream's test-buffer.c cases: context, lone surrogates): WebKit adds every run as UTF-16 with context. The port test pushes random UTF-16 with lone surrogates and context; test-buffer.c needs GLib.
- **HarfBuzz, the 16 disabled text-rendering tests:** upstream disables them itself (its DISABLED file: non-Unicode cmaps, rounding differences, under investigation); pinning their results would pin upstream's open questions.
- **HarfBuzz, language tags from pages:** HarfBuzz keeps every distinct tag in a list it never frees, so a page can grow it. The port test gives it hostile and many tags; how many a page can hand WebKit is WebKit's question.
- **libxml2, XHTML entities in a document:** WebKit sets its XHTML flag only from the external subset, which xmlParseContent never calls, so its entity path is live in documents with an XHTML public id, not in fragments: content and attribute values (`title='&nbsp;&LT;&AMP;x'`).
- **libxml2, WebKit's SAX mode on the entity attacks:** laughs, quadratic blowup, loops, nesting and the hostile corpus through WebKit's callbacks (ctxt->node NULL, an entity parsed again per reference), with its entityDecl hold-back and its own expansion limit.
- **libxml2, an undeclared entity in an XHTML document:** a warning (XML_WAR_UNDECLARED_ENTITY), wellFormed stays 1, the reference vanishes.
- **libxml2, WebKit's error handlers:** sax->error and sax->warning, no serror and no context handler (in 2.15 a context handler wins), DTD errors through ctxt->vctxt.error.
- **libxml2, parseAttributes** (every `<?xml-stylesheet?>`): a push parser given one UTF-16 chunk with terminate set, SAX startElementNs only, and nested inside the outer parser's instruction callback.
- **libxml2, xmlStopParser from a callback** (stopParsing): stop in startElementNs, push another chunk, free.
- **libxml2, WebKit's loader and output:** its entity loader's "" refusal (an empty entity, not a load error); its writeFunc returning 0 (XML_ERR_INTERNAL_ERROR past 4000 pending bytes: nothing is ever saved through it).
- **libxml2, upstream's testparser, testchar and testdict inside a block count:** they run unchanged, before the counting sections; their leaks are upstream's own tests' to find.
- **Fontconfig, the link:** CMake's FindFontconfig imports libfontconfig.a alone; WebKit's link must add libexpat.a and FreeType (fontconfig.pc's Requires).
- **Fontconfig, Skia's FontAccessible:** Skia opens each match's file with FreeType before taking it; the port test checks only that the file can be read.
- **Fontconfig, WebKit's fallback on real pages:** SkiaSystemFallbackFontCache's clusters (CJK with Latin, emoji with ZWJ, scripts with marks) as WebKit cuts them, and its cache per locale; the port test runs the same queries on chosen clusters.
- **GLib, no bus:** a WebKit boot with every D-Bus caller on its no-bus path (TimeZoneGLib's timedate1 proxy, Sandbox's portal check, the autoconfig proxy resolver, notifications, geoclue, MPRIS, accessibility, logind's DRM session) and nothing waiting on a bus; GLib refuses every bus address, so a caller that treats the refusal as fatal is a WebKit patch.
- **GLib, the process launcher:** ProcessLauncherGLib's GSubprocessLauncher with G_SUBPROCESS_FLAGS_INHERIT_FDS and take_fd, through GLib's posix_spawn path: each Web and network process gets exactly its descriptors, and is reaped.
- **GLib, polled file monitors:** FilePathWatcher on /etc/localtime (every process with a date cache), FileMonitorGLib and the network cache's dump file, each polled; a change seen within GLib's poll interval.
- **GLib, the injected bundle:** ModuleGlib and InjectedBundleGlib load a module with GModule (dlopen); whether WPE on TheTaaJ loads one at all, and from where, is WebKit's question.
- **GLib, threads:** TheTaaJ's C library gives a process at most 63 threads besides its first (64 signal slots, `SLOTS` in libc/c/signal.c; the 64th pthread_create gives EAGAIN, and g_thread_new aborts on it, as does WTF's Thread::create, a RELEASE_ASSERT). Counted from WPE 2.54.6's sources (LLInt only, so no JIT worklists and no VMTraps signal thread; Wasm's IPInt worklist one thread), C the processor count:
  - **Web process:** two IPC queues, EventDispatcher, one ThreadedCompositor per page, ScrollingThread, min(8, C/2) Skia CPU painting workers per page (never exit), min(C, 8) - 1 GC marker helpers, a collector thread per VM, libpas's scavenger, GLib's two; and without bound: one WorkQueue per SubtleCrypto (every window, frame and worker that touches `crypto`, SubtleCrypto.cpp:86), one per image decoded asynchronously (ImageFrameWorkQueue.cpp:66: images over 500 KB, or 100 KB animated, kept while animating), one per worker, C - 1 plus up to C for software filters on first use, up to 4 per ConvolverNode with Web Audio. About 18-22 on an ordinary page with 4 processors, 28-32 with 16; 40-65 on a heavy page (workers, frames using crypto, many large images, filters), past 75 in bad cases.
  - **Network process:** an IPC queue per process, one storage queue and three disk-cache queues per session, one per open Cache, a thread per cache-traversal read or write (up to 5), GLib's threaded resolver (up to 20) and GTask pool (10, growing while all are busy; TLS handshakes run there). 14-18 ordinary; a burst of new HTTPS hosts can pass 63 alone.
  - **UI program:** an IPC queue per child, the memory pressure and vblank monitors, the website data store's two, GLib's, GC helpers if it runs JavaScript: 12-30.
  - **So 63 is not enough with margin**, and capping pools alone cannot bound the per-frame, per-image and per-worker queues. Recommended (the user decides): (a) raise the C library's limit to 256 now (the signal target already packs the slot in 16 bits with a generation above it, so no ABI change; about 140 KB of static slot state; the shared `KEPT_INFOS` pool and the kernel's per-thread signal target limits grow with it), and later keep each thread's signal state in its thread record, so threads are limited by memory; and (b) cap WebKit anyway: `WTF_numberOfProcessorCores=4` in each WebKit process's environment (Skia workers, GC markers, filter pools, hardwareConcurrency), `JSC_numberOfGCMarkers=2`, `WEBKIT_SKIA_CPU_PAINTING_THREADS` if lower is wanted; patches: one shared SubtleCrypto queue (or made on first use), one shared image decoding queue, the cache's per-I/O threads on a WorkQueue, and GLib's resolver (gthreadedresolver.c, 20) and GTask pool (gtask.c) capped. With both, about 20-35 on a heavy page. The boot test counts each process's threads on a heavy page.
- **libgcrypt, start and randomness:** each web and network process calls PAL::GCrypt::initialize (16 KiB secure memory); gcry_pk_genkey, ECDSA, OAEP and PSS draw from getentropy alone (`ports/libgcrypt/UPSTREAM`); the Web Crypto test pages of WebKit's LayoutTests (crypto/subtle) for every algorithm WebKit's gcrypt code has.
- **libgcrypt, X25519 of a small-order point:** GCryptRFC7748 returns the all-zero secret and CryptoAlgorithmX25519 must refuse it (OperationError), as its generic code does.
- **libgcrypt, ECDH's derive:** gcry_pk_encrypt of the private scalar with the peer's public key, and 1.12.5's check of that key: an off-curve peer point is an OperationError.
- **libtasn1, Web Crypto's key imports and exports:** importKey and exportKey in spki and pkcs8 for RSA, EC (P-256, P-384, P-521), Ed25519 and X25519 through PAL's tasn1 code, with the crypto/subtle LayoutTests; keys whose DER libtasn1 takes but DER would not (a long length, an extra leading INTEGER byte, set unused bits) and what WebKit then does with them.
- **libffi, no jit in any WebKit process:** every WebKit process's manifest lacks `uses jit`, and a WebKit boot with GObject signals (the generic marshaller) works there: ffi_call only, closures refused. A WebKit build that ever links libgirepository, or calls ffi_closure_alloc, fails this item.
- **libepoxy, no GL in the CPU path:** the no-EGL patch's boot (§5): every WebKit process runs pages with acceleration off and no GL library, and none ends on epoxy's "Couldn't open libEGL.so.1" (or libGLESv2's) abort. Every WebKit source is compiled with `__TAAJ__` defined (epoxy's `eglplatform.h` has only a TheTaaJ arm for TheTaaJ's compiler), and WebKit never sets `epoxy_resolver_failure_handler`.
- **libsoup's HTTP/2 limits (nghttp2):** libsoup sends no SETTINGS_MAX_HEADER_LIST_SIZE, so one response can give its header callback over 500 MB of header values (an HPACK bomb within nghttp2's CONTINUATION limit; `ports/nghttp2/UPSTREAM`). `ports/libsoup/libsoup.patch` adds `{NGHTTP2_SETTINGS_MAX_HEADER_LIST_SIZE, 262144}` to the SETTINGS in soup_client_message_io_http2_new (done; the port test checks the value and a 300 KiB header list refused); nghttp2 then resets the stream at the limit (counted per header block; trailers are a second block). nghttp2's flood limits (8 CONTINUATIONs, 32 SETTINGS entries, 1000 ACKs waiting, the glitch rate) stay at their defaults.
- **libpsl, the public suffix list:** built in from publicsuffix/list at one commit (`ports/libpsl/UPSTREAM`); it changes only with a new build, tested as the first was. libpsl opens no file: psl_latest, which libsoup calls, never loads one (upstream loads a newer public_suffix_list.dat from the working directory). There is no IDNA library at run time, so hosts must reach libsoup as WebKit's URL parser gives them, punycode and lowercase; a non-ASCII upper-case host would not match.
- **libxkbcommon, the TheTaaJ platform's keymap:** the platform gives WPE the active layout's keymap from input/src/xkb.rs by wpe_keymap_xkb_update (the WPEKeymapXKB fallback from names always fails: patch list item 8), gives another keymap when Alt+Shift switches to US, keeps the state's masks from the Decoder's Shift, Caps Lock and AltGr (Mod5), composes dead keys itself (WebKit uses no xkb_compose), and gives the US key with Ctrl or Alt on layouts that are not Latin. WPE logs "Could not add default XKB include paths" once per context: expected. WPE's get_modifiers never reports Meta on any keymap (Meta is virtual, the serialized mask real), and never reports Caps Lock consumed (its mask gives Lock depressed, which the Locked indicator never shows): whether WebKit's key events need either is WebKit's question.

- **Every WebKit process registers the TLS backend first:** the UI program, the Network process and the Web process each call `taaj_gio_tls_register ()` in main before anything of GIO's (it returns TRUE only if the backend is GIO's default; later calls only answer again). A process that reaches `g_tls_backend_get_default` first gets GIO's dummy backend and every https:// load fails ("TLS support is not available"), never silently without checks. The boot loads an https:// page in each process kind that fetches.
- **libsoup, HTTPS:** libsoup's upstream tests that the libsoup port skips for TLS (hsts, hsts-db, ssl, http2) over the real backend (the backend's port already fetches over HTTP/2 and HTTP/1.1 through libsoup, and checks libsoup's `accept-certificate` handler never runs); a refused certificate is an error page with no way past it (decision 2), its message taaj/tls.h's reason, with no certificate and no flags (WebKit takes both from the signal that never comes).
- **libsoup, cancelling a stalled HTTP/2 request:** a request cancelled before its headers while its server is quiet ended only at the connection's read timeout (120 s), and that then failed the connection with every other stream on it (`ports/libsoup/UPSTREAM`, upstream item 4). `ports/libsoup/libsoup.patch` item 4 fixes it: the cancel resets the stream at once and the connection goes on (done; the port test checks both before the headers and in the body). The case to run in WebKit: a page's stalled subresource cancelled on navigation, with other loads on the same origin going on.
- **libsoup, asynchronous requests only:** libsoup's HTTP/2 connection reads only for the way it was made, so synchronous and asynchronous requests cannot share one. WebKit makes every request asynchronously; a synchronous caller anywhere in WebKit (none is known) would hang on an HTTP/2 connection.
- **libsoup, redirects:** a POST answered by 307 or 308 is not followed by libsoup (it follows those for safe methods only) and 301, 302 and 303 turn a POST into a GET; WebKit's own redirect handling (NetworkDataTaskSoup) decides what the page sees.
- **libsoup, Content-Encoding:** "GZIP" (any case but lower) is passed on undecoded (upstream item 6), and more than 8 codings are passed on undecoded (the patch); WebKit then gets coded bytes, as for any coding libsoup does not know.

### WebKit patch list

Bugs in WebKit's use of these libraries, to fix in the WebKit port:

1. **Runs in a script with no direction of its own are read as glyphs.** For Old Hungarian, Old Italic, Runic, Tifinagh (`HB_DIRECTION_INVALID`), when ComplexTextControllerSkia gives the run the script's own direction, HarfBuzz refuses to shape it and the buffer still holds characters; hb_shape returns nothing and WebKit checks nothing after it. Fix: give such runs the run's own direction (or check the buffer's direction, or its content type GLYPHS after shaping, and fall back).
2. **The font functions race on first use.** harfBuzzFontFunctions() keeps them in a plain static pointer made on first use, with no lock: threads shaping first at once race. Fix: a function-local static (thread-safe initialisation) or std::call_once.
3. **The XHTML entity forms lack a terminating NUL.** getXHTMLEntity writes the '&' and '<' forms (character references) into its shared entity without a NUL, and libxml2 2.15 reads an entity's content to its NUL, not its length: "&LT;&AMP;" reads "<&;". Fix: write the NUL (copy the form's length plus one).
4. **The fallback leaks a character set when no font set was made.** SkiaSystemFallbackFontCache::fontForCharacters returns at `if (!fontSetCache) return nullptr;` without FcCharSetDestroy(charSet); the null is kept in m_cache for the locale, so every later fallback for that locale leaks one (when FcFontSort finds no fonts). Fix: destroy the set before that return.
5. **RSA inputs of the wrong length are taken.** WebKit's gcrypt code hands libgcrypt an RSA-OAEP ciphertext and an RSA-PSS or PKCS #1 v1.5 signature as bytes of any length, and libgcrypt reads them as numbers: leading zero bytes vanish and a ciphertext not below n is reduced modulo n (Wycheproof RSA-OAEP 27, 28, 30 and RSA-PSS 104 are accepted). RFC 8017 refuses any input not exactly the modulus's length (and a ciphertext not below n). Fix: in CryptoAlgorithmRSA_OAEPGCrypt, CryptoAlgorithmRSA_PSSGCrypt and CryptoAlgorithmRSASSA_PKCS1_v1_5GCrypt, refuse (OperationError for decrypt, false for verify) an input whose length is not the key's modulus length, and a ciphertext whose bytes compare at or above n's.
6. **AES-KW unwraps fewer than 8 bytes.** CryptoAlgorithmAESKWGCrypt's platformUnwrapKey sizes its output `data.size() - 8` with no check, and CryptoAlgorithmAESKW::unwrapKey checks nothing first, so a wrapped key of 0-7 bytes from the page wraps the size around: the web process ends on the allocation. Fix: refuse (OperationError) a wrapped key shorter than 24 bytes or not a multiple of 8, as RFC 3394 allows nothing else (libgcrypt refuses the rest itself), before calling libgcrypt. The boot test counts the Wycheproof vectors under 8 bytes as the caller's refusals: to be looked at again when this patch is made.
7. **An unchecked modifier index is shifted.** WPEKeymapXKB's xkbModifiersFromWPEModifiers and wpeModifiersFromXKBModifiers shift `1 << xkb_keymap_mod_get_index(...)` without checking for XKB_MOD_INVALID: a keymap with no "Meta" (or any of the names) shifts by 0xffffffff, undefined behaviour. Fix: skip a name whose index is XKB_MOD_INVALID or 32 or more.
8. **The fallback keymap is a NULL state when names fail.** wpe_keymap_xkb_new() compiles "evdev", "pc105", "us" from names and calls xkb_state_new on the result unchecked; on TheTaaJ there are no XKB files, so it always fails and xkb_state_new(NULL) follows. Fix: check the keymap; and the TheTaaJ platform gives its own keymap (integration list), never relying on the fallback.

The host tools (Ruby, unifdef, Meson, autoconf, automake) are the user's to install. Until they are there, the work is phase 2's libc and kernel gaps, and the ports that build with CMake alone.

## 10. Phase 2 design: descriptors that travel (SCM_RIGHTS and posix_spawn)

*Written 2026-12-31, before the code. `de3824cb4` added objects with no name (`shm_open(SHM_ANON)`, `memfd_create`). This part makes them, socket-pair ends, pipe ends and files reach another program in two ways. One is over a `SOCK_SEQPACKET` pair (`sendmsg` and `recvmsg` with `SCM_RIGHTS`, WebKit's IPC). The other is to a program `posix_spawn` starts, at descriptor 3 and up (WebKit's launcher hands the IPC end so).*

**One description of a descriptor, for both ways.** `abi::descriptors` already describes a descriptor in a message: a file (FILE, its channel to the file service) or a stream end (READ, WRITE). posix_spawn's descriptor channel uses it today. TheKernel's `abi` gets two more kinds, each bringing one handle:

| Kind | Message | Handle |
|---|---|---|
| `PAIR` (6) | `[descriptor] [PAIR] [flags: 1 SEQPACKET, 2 O_NONBLOCK, 4 shut for writing]` | the pair end's channel, with SEND, RECEIVE, DUPLICATE and TRANSFER |
| `SHM` (7) | `[descriptor] [SHM] [flags: none yet, 0] [mode, 4]` | the memory object: READ, plus WRITE only if the descriptor writes, with DUPLICATE and TRANSFER. Rights only shrink, so a read-only descriptor stays read-only in every program it reaches |

Decoding is strict, as MASK's already is (`abi/src/lib.rs:3363-3366`). Unknown flag bits, a mode over 0o7777, or a wrong length make the entry bad.

The SHM entry carries no size, id or "written" bit, because none of them could be trusted:

- The size comes from the object itself (`memory_size`, syscall 23), which also refuses a handle that is not memory. A claimed size larger than the object would make `mmap(MAP_PRIVATE)`'s copy (`mmap.c:357`) fault inside the receiver.
- Whether it writes comes from trying `duplicate(handle, READ|WRITE)`.
- The id (`st_ino`) comes from the receiver's own counter (`shm.rs`'s `unnamed_id`), since every program's counter starts at the same number. So the same object received twice has two `st_ino`s, unlike Linux.

A library that does not know a kind drops the entry and closes its handle, as `inherit` already does (`descriptors.rs:378-399`). That keeps an old program safe under posix_spawn. **It does not cover SCM_RIGHTS:** a statically linked program with today's libc reads a RIGHTS record as the end of the connection (`pipes.rs:277`). Only programs built after this change can take part.

**A shared memory object must be plain memory.** Any program can make a memory object filled by its own pager (`memory_paged`, `abi/src/lib.rs:532-547`, no right needed). A receiver that touches it waits for that pager without end, or is ended by a "page lost" answer (`abi/src/lib.rs:552-554`). Linux has nothing like the wait, and the Web process is the side that cannot be trusted. So `adopt` refuses an SHM object from a peer unless it is plain memory. **The kernel cannot say so today, so this needs a TheKernel query.** Decided 2026-12-31: a new read-only `memory_info(handle)` gives an object's kind (plain, paged, device, ...) and size. It is additive, with `memory_size`'s ABI unchanged, and is built on TheKernel's `webkit-1` branch. Until it exists, receiving SHM over SCM_RIGHTS stays refused, so **it is on phase 2's critical path**: out-of-line bodies, the CPU frame path, filters and bitmaps all need it. posix_spawn, whose parent is trusted, can still hand SHM on. The same hole may exist in services that map memory programs send them; they are audited separately.

**libc's `passing.rs`.** It has two functions, and both ways use them:

- `describe(open)` turns a descriptor into an entry and a copy of its handle:
  - a file: FILE, from `File::share`;
  - a pipe end: READ or WRITE;
  - a socket pair's end: PAIR;
  - a shared memory object: SHM.

  Bytes this program's reader already took from a pipe or pair stay with it, as they do for a pipe handed at 3 and up today.

  What cannot travel is refused with **EOPNOTSUPP**: TCP and UDP sockets, listeners, AF_UNIX sockets that are unnamed or bound, ends of named connections (their peer's pid and name would be lost), the terminal, standard input that is the keyboard, and window watches. A shared memory object not yet sized has no object to send, so it is refused with **EINVAL**.

  What travels is a **snapshot**, not a shared open file description. O_NONBLOCK, and a file's offset, are copied once and then go their own way in each program, as they already do for posix_spawn.
- `adopt(entry, handle, from)` turns an entry back into a descriptor's `Open`. `from` says whether a trusted parent (spawn) or a peer (recvmsg) sent it.
  - For SHM it makes a `ShmObject` holding the object, as above, with an empty name. So it never asks a file service.
  - **A FILE from a peer is refused** (its handle closed, MSG_CTRUNC), for now. Its handle is a channel the sender chose, perhaps served by the sender itself. Every later fstat, read, mmap or `*at` would then parse the peer's replies with a client written for the real file service (`user/src/files.rs`), and an mmap could be answered with a pager-backed object, the hang below. Its path is also the sender's word: the receiver would resolve `openat(fd, "../x")` (`at.rs:125-128,150-151`) and `fchdir(fd)` (`status.rs:738-745`) in its own namespace, a confused deputy. No WebKit message needs FILE on TheTaaJ (the next part: SharedBuffer is copied; the descriptors are shared memory and pair ends). It can come later, once every memory object a file reply brings passes the plain-memory check, the client has been reviewed against a hostile server, and the path is marked not a namespace path as `CHOSEN_PATH` is (`descriptors.rs:133-135`). posix_spawn's trusted parent keeps handing files on.
  - `inherit` uses `adopt` in place of its own match.

**posix_spawn.** `standard_for` hands socket-pair ends and shared memory objects to the child at descriptors 3 and up, through `describe`, as new entries on the descriptor channel. At 0 to 2 they are not handed on, as before: a child's standard streams stay streams. This closes the gap the review of §2 found (`spawn.rs`: "sockets, which cannot be handed on yet").

- GLib's launcher calls `g_subprocess_launcher_take_fd(fd, fd)` (`ProcessLauncherGLib.cpp:234-236`), which is `adddup2(fd, fd)`. That clears close-on-exec (POSIX 2024). The `Dup2` action already does so (`spawn.rs:1162-1172`).
- **The descriptor channel's queue holds 32 messages** (`CHANNEL_QUEUE_MAX`), and spawn fills it, one entry per message, before the child starts (`spawn.rs:1460-1499`). Once pairs and objects travel, GLib's "inherit every descriptor" can need more than 32. So a new descriptor-channel kind, `BATCH`, carries up to 8 entries with their 8 handles in one message, laid out as a RIGHTS record is. 32 messages of 8 is 256, `OPEN_MAX`, all sent before the start as today. (Mounts count among them, and a umask that is sent takes a message of its own: 248 then.)
  - That keeps exec (`abi::init::EXEC`, where no one is left to send later) and a child started stopped (`init::STOPPED`) working, with no waiting and no thread.
  - Sending after the start was considered and refused. It cannot work for exec, it deadlocks with a stopped child, it hangs on a child that never reads, and a parent killed half-way leaves the child a partial table.
  - A batch's rules differ from a RIGHTS record's: its sender is the trusted parent, so MOUNT entries are allowed. MASK brings no handle, so it is always sent alone, first. Mounts keep their order across singles and batches, because a later mount over an earlier one depends on it (`spawn.rs:1475-1478`). Batches are planned by bytes as well as by count, so each fits `MESSAGE_MAX`.
  - Single entries go first, and batches only for what does not fit. Today's `inherit` receives with room for 1 handle, so an old child stops at the first batch (BufferTooSmall) and loses only the overflow. That overflow fails with EMFILE today anyway. Documented.

**`sendmsg` with SCM_RIGHTS.** This works on an end of a `SOCK_SEQPACKET` pair or of a named `SOCK_SEQPACKET` connection. Both are plain channels (`Is::Pair` with `seq`, `sockets.rs:1288,1330-1333,1397-1398`), as on Linux.

1. The control data must be well formed: `SOL_SOCKET`/`SCM_RIGHTS` messages only (otherwise EINVAL), and at most **8 descriptors in all** (`abi::MESSAGE_HANDLES_MAX`; past them **ETOOMANYREFS**).
   - Linux gives EINVAL only past its 253 (`SCM_MAX_FD`). ETOOMANYREFS, Linux's "too many in flight", tells a caller that the control data is well formed but holds more descriptors than this system carries.
   - One message carries them atomically, so libc never splits or joins. WebKit sends more than 8 in some messages; the next part counts them and says how they still arrive.
2. The size is checked first: over `abi::MESSAGE_MAX` it is **EMSGSIZE**, before any handle is copied.
3. Every descriptor is then described. If any is refused, or EBADF, the copies already made are closed and nothing is sent.
4. One channel message carries all of them: `[RIGHTS] [count] [length of each entry, 2 bytes each] [entries] [data]`, with the handles in entry order. `RIGHTS` is a new `abi::stream` kind.
5. **Every failure closes the copies.** Each one has its errno:
   - EAGAIN with MSG_DONTWAIT or O_NONBLOCK;
   - EINTR;
   - EPIPE (with SIGPIPE unless MSG_NOSIGNAL);
   - **EINVAL** when the kernel refuses a handle: a channel end sent over its own channel, or one that would close a cycle (K66, `ipc.rs:776-778,788`, `cap.rs:202-205`). Linux accepts both and collects them later;
   - ENOBUFS for OutOfMemory.

   A blocking send that finds the queue full keeps its copies while it waits, and sends them when there is room.
6. Control data on any other socket, including a `SOCK_STREAM` pair, stays **EOPNOTSUPP** as today. The data of a stream pair joins up in the channel, and handles cannot join with it.

**How many descriptors one WebKit message sends** (counted in the 2.54.6 source, 2026-12-31; paths under `Source/WebKit/`).

*The channel's own rules.* WPE builds `Platform/IPC/glib/ConnectionGLib.cpp` (`SourcesWPE.txt:63`), not `unix/ConnectionUnix.cpp`. It is the same protocol over a non-blocking `GSocket`, and GLib's `GUnixFDMessage` makes the `SCM_RIGHTS` control data, so the descriptors still go through libc's `sendmsg` and `recvmsg`. In `ConnectionGLib.cpp`:

- line 52: `s_attachmentMaxAmount = 254`;
- line 391: `sendOutgoingMessage` refuses more than 253;
- lines 397-398: a body over `s_messageMaxSize` (4096, line 51) goes out of line, into a shared memory object that is itself one more attachment;
- lines 483-499: a send that would block keeps the message as pending, waits for `G_IO_OUT` and sends it again on the connection queue. `platformCanSendOutgoingMessages` (377-384) holds every later message back until then;
- lines 258-261: a receive with `MSG_CTRUNC` is a read failure, and the connection closes.

The credentials `ConnectionGLib.cpp` can send (`sendCredentials`, line 520) are used only inside Flatpak or bubblewrap (`Shared/AuxiliaryProcess.cpp:144-146`, `ProcessLauncherGLib.cpp:289`). TheTaaJ's launcher does not use them, so `SCM_CREDENTIALS` stays unneeded. `g_socket_new_from_fd` (line 100) asks a pair end its type and family (`getsockopt(SO_TYPE)`, `getsockname`) and makes it non-blocking. Those are checked when GLib is ported (phase 1).

Every descriptor in a message comes from `Encoder::addAttachment`. On TheTaaJ that is called only for a `UnixFileDescriptor` (`Platform/IPC/unix/ArgumentCodersUnix.cpp:37,42`). A `SharedMemory::Handle` is one (`Shared/WebCoreArgumentCoders.serialization.in:1662`). So is a `ShareableBitmap` handle, a `ShareableResource` handle and a connection handle.

*What does not carry descriptors on TheTaaJ.*

- `SharedBuffer` data is always copied into the message on Unix-socket builds (`WebCore/platform/SharedBuffer.cpp:139`: `if (useUnixDomainSockets || size() < minimumPageSize) return segmentSpans();`). So it is 0 descriptors, which covers resource data, blobs (`BlobPart`), Cache Storage records, service-worker scripts, pasteboard data and form files.
- Sandbox extension handles carry no descriptor off Apple.
- The Cocoa-only vectors are off for WPE: `RestoreAppHighlightsAndScrollToIndex` (`ENABLE(APP_HIGHLIGHTS)`) and `CreateBitmapsFromImageData` (`PLATFORM(COCOA)`), both in `WebProcess/WebPage/WebPage.messages.in:818,969`.
- `hostFileDescriptor` and `hostClientFileDescriptor` need `USE_WPE_RENDERER`, which only `ENABLE_WPE_LEGACY_API` sets (off, `cmake/OptionsWPE.cmake:302-305`).

*Fixed counts, with the switches of §1.* A script listed every message and every serialized type that holds one of the handle types, followed down through nested types (`*.messages.in`, `*.serialization.in`). The largest fixed counts are:

| Message | Descriptors |
|---|---|
| `ShowContextMenuFromFrame` (`UIProcess/WebPageProxy.messages.in:314`), through `WebHitTestResultData` (`Shared/WebHitTestResultData.serialization.in:63,64,77`) | an image's memory, its bitmap, and a link text indicator of 3 images (`WebCoreArgumentCoders.serialization.in:1690-1692`, possibly Cocoa-filled only): **at most 5** |
| `DidCreateDMABufBuffer` (`Shared/glib/DMABufBufferAttributes.serialization.in:29`, at most 4 planes); `GraphicsContextGLExternalImageSource` (`Shared/WebGL.serialization.in:109`) | at most 4, but GL paths only (phase 8) |
| `DidCreateSHMBuffer`, `Frame`, `ReleaseBuffer` (the CPU frame path: `UIProcess/glib/AcceleratedBackingStore.messages.in:30,37`, `WebProcess/WebPage/CoordinatedGraphics/AcceleratedSurface.messages.in:29`) | 1 each |
| `GetNetworkProcessConnection` and other connection set-ups | 1 or 2 |

Adding 1 for an out-of-line body, a fixed message needs **at most 6**.

*Counts with no limit but 253.* Three things on WPE can go past 8:

1. **Content filters.** Each compiled filter list is one shared memory object (`Shared/WebCompiledContentRuleListData.serialization.in:27`). `UserContentControllerParameters` carries all of a page's lists (`Shared/UserContentControllerParameters.serialization.in:30`, from `WebUserContentControllerProxy.cpp:177-181`). It travels in:
   - `WebPageCreationParameters` (`WebPageProxy.cpp:14304`), the page's creation;
   - `RemoteWorkerInitializationData` (`WebProcessProxy.cpp:3003`), each service or shared worker process;
   - `WebsitePoliciesData` (`API/APIWebsitePolicies.cpp:134`), inside `LoadParameters` and `PolicyDecision`;
   - `NetworkContentRuleListManager::AddContentRuleLists` with all lists at once (`Network/NetworkProcessProxy.cpp:1499-1502`).

   A browser with 9 or more filter lists (`webkit_user_content_manager_add_filter`) sends 9 or more descriptors in its very first page message. Adding one list later sends 1 (`WebUserContentControllerProxy.cpp:398,401`).
2. **`WebKitUserMessage` with a `GUnixFDList`**, the public API between the browser and its Web process extension. It sends every descriptor in the list (`Shared/glib/ArgumentCodersGLib.cpp:185-199`). TheTaaJ's browser decides how many it puts there.
3. **`UserData`**, an API object tree that may hold an array of images (`Shared/API/APIObject.serialization.in:33`). WPE's GLib API does not fill it with images, but the type allows it.

`WKJSBuffer` lists (`UserContentControllerParameters.buffers`) would be a fourth, but only Apple's API adds them (`addJSBuffer` has no GLib caller).

**So refusing with ETOOMANYREFS alone breaks WebKit at run time**, at the first page whenever 9 or more filter lists are installed. Content filters are how an ad blocker works in WPE. A cap on lists in the browser would hide the problem, not remove it. Two ways out:

- **(a) TheTaaJ's WebKit patch splits a message's descriptors.**
  - WebKit already has the pattern. On Android, `ConnectionGLib.cpp` sends a message's hardware buffers as records of their own after it. `MessageInfo` counts them (`Platform/IPC/unix/UnixMessage.h:49-57`), the sender keeps the rest pending across a full socket (`sendOutgoingHardwareBuffers`, 551-596), and the receiver reads them before it decodes (`receiveIncomingHardwareBuffers`, 598-624, called at 330-336).
  - TheTaaJ's patch does the same for descriptors, in `ConnectionGLib.cpp` and `UnixMessage.h` only (estimate about 80 lines). A message with more than 8 descriptors goes as its first record: its `MessageInfo` (with the count of descriptors still to come), all its `AttachmentInfo`, its inline body, and the first 8 descriptors. It is followed by continuation records, each one marker byte and up to 8 more descriptors.
  - The receiver joins them before it decodes. A record that is not a continuation where one is due, or one with too many descriptors, is a protocol error and closes the connection, as a bad message does today (line 141).
  - **What the patch must get right**, from the review of this part:
    - **Received descriptors survive between records.** `readyReadHandler` clears the read buffer and the received descriptors at the top of every record (lines 300-302). The patch keeps the descriptors already received, and the count still due, across records. It also keeps them across a return on WOULD_BLOCK in the middle of a set, as `m_pendingIncomingHardwareBufferCount` does (line 289).
    - **A continuation is never decoded as a message.** Today each record goes straight to `createMessageDecoder` (lines 336-339). A continuation's marker byte is taken out there. It is kept on the wire because a 0-byte read means closed (line 316).
    - **No RELEASE_ASSERT on what the peer controls.** The Android path asserts on the record's size and on "nothing pending" (lines 327-333). Copied, those would let a Web process crash the UI or Network process. Every such check closes the connection instead.
    - **The "still to come" count is checked first.** It is checked against the `AttachmentInfo`'s non-null count, and nothing is reserved or waited for on the strength of it.
    - **A blocked send resumes; it never resends.** Today the pending path resends the whole `UnixMessage` (lines 483-499). Resending after a blocked continuation would repeat the first record and its descriptors. The patch keeps per-continuation progress, as `m_outgoingHardwareBuffers` does. `platformCanSendOutgoingMessages` (377-384) holds later messages back while continuations are pending.
    - Descriptors not yet given to a decoder are closed when the connection closes.
  - Order is safe: one queue sends on a connection, and nothing else is sent while records are pending (377-384). So nothing comes between the records. The connection's end is close-on-exec, so no other program holds a copy that could send in between.
  - libc stays one record, one `sendmsg`, atomically.
  - The cost is an extra record per 8 descriptors, only in the rare messages above. The patch is TheTaaJ's to carry, since upstream assumes Linux's 253.
- **(b) TheKernel raises `abi::MESSAGE_HANDLES_MAX`.** Linux allows 253 (`SCM_MAX_FD`). The kernel copies a message's handle numbers to a stack array of that size (`kernel64/src/ipc.rs:597-610`, K251). At 253 that array is 2 KiB of kernel stack, and a queue of 32 messages (`CHANNEL_QUEUE_MAX`) could pin 8096 handles. A middle value (32 or 64) still needs (a) or a cap, and every program's receive buffers grow with it. **This is a kernel question for the user.**

**Decided (2026-12-31): (a).** The kernel's limit stays at 8. libc's limit and ETOOMANYREFS stay as written. (a) keeps the kernel and libc atomic, carries all 253, and follows a pattern WebKit already ships. It touches only WebKit's GLib channel, which TheTaaJ patches anyway (§2). The patch comes with the WebKit port (phase 3). Its tests:

- a message carrying 20 descriptors arrives whole, in both directions;
- a peer that sends a first record and only some of its continuations, then closes: the receiver closes the connection, and every descriptor it already received is closed;
- a malicious Web process that sends a continuation where none is due, continuations out of order, or more descriptors than its `AttachmentInfo` says: the UI and Network processes close the connection without leaking a descriptor. The test counts the receiver's open descriptors before and after.
- a continuation that blocks on a full socket in the middle of a set, then completes: no first record is sent twice, and no descriptor is lost;
- a receiver that gets the first record alone and must wait for the rest.

**`recvmsg` on such an end.**

*Flags.* recvmsg takes MSG_DONTWAIT, MSG_NOSIGNAL (ignored on receive, as on Linux) and **MSG_CMSG_CLOEXEC**. Today recvmsg goes through recvfrom, which refuses every flag but MSG_DONTWAIT (`sockets.rs:1493-1495`), and `sys/socket.h` has no `MSG_CMSG_CLOEXEC`. The header gets Linux's value, `0x40000000`. GLib adds that flag to every receive when the header defines it, so recvmsg must accept it in the same change, or every GLib receive fails.

`msg_flags` gets MSG_TRUNC when a record's data did not fit (the rest of that record is dropped, as for SEQPACKET on Linux), and MSG_CTRUNC as described below. Today `unix.c:361-362` always clears them.

*One rule for every receive on a pair.* Every receive takes a record with room for 8 handles, whatever it wants. **Any handle not installed as a descriptor is closed.** That covers:

- a RIGHTS record read by `read`, `recv`, or a `recvmsg` with no control buffer. Its data is given, as Linux drops descriptors a plain read does not ask for;
- a DATA or shut record, or one of an unknown kind, that carries handles. Only a raw `taaj::send` makes one. The rule stops such a crafted message from leaving handles in the receiver's table (`pipes.rs:270-275` ignore the count today).

So the reader is never stuck. Today a record with handles is refused to a receive with no room for them (`BufferTooSmall`), and the pair reads as ended (`pipes.rs:158,277`).

*A RIGHTS record is checked before anything is installed:*

- `count` is at most 8 and equals the handles received, with handle i belonging to entry i;
- the length fields add up to no more than the message;
- each entry is a kind that brings exactly one handle: FILE, READ, WRITE, PAIR, SHM. **MOUNT and MASK are refused** here, since a mount adopted from a peer would put a name in the receiver's namespace;
- the `descriptor` byte is ignored;
- an SHM or PAIR handle must have DUPLICATE (else the WRITE probe reads it as read-only, and `shm.rs:361`'s duplicate makes every mmap fail). SHM must be plain memory and have READ, checked with `memory_info`.

No query gives a channel's kind, so a READ, WRITE or PAIR handle is not checked further. A wrong one only makes that descriptor read as ended or write EIO, and handles in its records are closed by the rule above. The same goes for a PAIR entry's SEQPACKET bit: a lie only garbles that one connection's framing.

If the header fails (count, lengths), there is no telling where the data starts. **All its handles are closed, the record is dropped, and recvmsg fails with EBADMSG.** WebKit then closes the connection, as it does for any receive error (`ConnectionGLib.cpp:300-318`).

If the header is sound but one entry is bad, that one handle is closed and MSG_CTRUNC is set. An entry is bad if it does not decode, has the wrong kind, or its handle does not match it (for example an SHM that is not plain memory). The other descriptors and the data are delivered.

*Installing.* A RIGHTS record gives its data to the iovecs and its descriptors to the control buffer: one `SCM_RIGHTS` message, the lowest free numbers. Installing them and marking them close-on-exec (`MSG_CMSG_CLOEXEC`) happen under one hold of libc's descriptor table. So a posix_spawn on another thread never hands on a descriptor before it is close-on-exec. If the control buffer has room for only k, the first k are installed, the rest are closed, and MSG_CTRUNC is set, as Linux does.

*A full handle table.* The kernel refuses the whole receive with TooManyHandles and leaves the record queued (`kernel64/src/ipc.rs:1522-1523`). Linux would install what fits and set MSG_CTRUNC, which TheTaaJ cannot do without a kernel change. So recvmsg, and a plain read of a record with handles, fail with **EMFILE** and leave the record where it is. A caller that closes descriptors can read it again. Unlike today, it does not read as the end of the connection. Each call returns at once, never blocking. But later records on that end wait behind it, and `poll` keeps saying readable, so a main loop that ignores the error spins. EMFILE is not one of read(2)'s POSIX errnos. WebKit closes the connection on it (`ConnectionGLib.cpp:300-318`).

**A read-only copy of a shared memory descriptor.** `taaj_shm_readonly(fd)` (`sys/mman.h`, TheTaaJ's own) gives a new descriptor of the same object that can only read. TheTaaJ's WebKit patch calls it in `SharedMemory::createHandle(Protection::ReadOnly)` (WebKit bug 131542). A receiver then cannot write memory the sender meant it only to read. Its errors: EBADF if `fd` is not open, EINVAL if it is not shared memory or not yet sized, and EMFILE if the table is full.

**What this does not do:**

- descriptors over `SOCK_STREAM` pairs or stream connections: those are byte streams in a stream channel;
- more than 8 descriptors in one message (WebKit's patch splits them, above);
- shared open file descriptions (snapshots, above);
- receiving shared memory over SCM_RIGHTS before the kernel can say an object is plain memory (above);
- files from a peer (above);
- `SCM_CREDENTIALS`: the kernel does not say who sent a message, so SO_PEERCRED stays a claim.

Each one is refused with its errno, never half done.

**Tests**, in clib's `pass` part and booted:

- in one program: every kind sent and received over a pair, then used on the receiving descriptor (a pipe read, a pair written, a file read at its offset, an object mapped and the same bytes seen);
- a child started by posix_spawn with a pair end handed as `adddup2(fd, fd)`, as GLib's launcher does, and another at descriptor 4. It receives an object, a pipe and a file over the pair, writes into the object, and the parent sees it;
- spawn with more than 32 descriptor entries, and exec and a stopped spawn with more than 32;
- a child that never reads its descriptor channel: spawn still returns;
- a child with an old libc given kinds 6 and 7: it drops them and runs;
- a read-only copy cannot be mapped writable, either here or in the child;
- the refusals, each with its errno:
  - 9 descriptors, a stream pair, a TCP socket, a named connection's end, an object not sized, a bad control message;
  - an end sent over its own channel, and a cycle;
- crafted records sent with a raw `taaj::send`:
  - a bad count, and lengths that overrun;
  - MOUNT and MASK kinds;
  - a channel claimed as SHM, and unknown flag bits;
  - DATA and shut records carrying handles;
- a pager-backed object sent as SHM, refused; a FILE from a peer, refused; an SHM or PAIR handle without DUPLICATE, refused;
- after every error path, the handle count is checked unchanged;
- truncation: a control buffer for one of three gives MSG_CTRUNC, and the two others are closed (their peer sees the end); data cut short gives MSG_TRUNC;
- a receiver whose handle table is full gets EMFILE, then reads the record after another thread closes some descriptors;
- `MSG_CMSG_CLOEXEC`, MSG_NOSIGNAL and MSG_DONTWAIT on recvmsg;
- two threads, and two programs, receiving on one end: each record's descriptors come with its own data;
- `openat(fd, "..")` and `fchdir(fd)` on a FILE received over a pair: refused;
- a `read` of a RIGHTS record gives its data, and the next record follows;
- the abi's encode and decode as host tests in TheKernel, with hand mutants.
