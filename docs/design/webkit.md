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
| `ENABLE_INTROSPECTION`, `ENABLE_DOCUMENTATION`, `ENABLE_WEBDRIVER`, `ENABLE_MINIBROWSER`, `ENABLE_WPE_QT_API`, `ENABLE_XSLT` (back once libxslt is ported) | Build tools, or not needed for a first browser |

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
| libxml2 ≥ 2.9.13 | required | no | ~2.4 MB | MIT | - |
| libxslt | for `ENABLE_XSLT` | no | ~1.6 MB | MIT | later |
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
| **Descriptors over a socket pair (SCM_RIGHTS).** libc refuses them today (`sys/socket.h`; unix-named-1's journal: a descriptor is more than its handle) | WebKit's IPC: every shared-memory handle and every new connection (`Platform/IPC/unix/ConnectionUnix.cpp`, `sendmsg`/`recvmsg` on `SOCK_SEQPACKET` pairs) | **M (estimate 1-2 weeks).** libc sends each descriptor's kind and state beside its handle, for shared memory, socket-pair ends, pipes and read-only files. WebKit may attach up to 254 descriptors to one message (`attachmentMaxAmount`), but a channel message carries 8 handles (`abi::MESSAGE_HANDLES_MAX`). So either libc splits and joins, or TheTaaJ's patch lowers the maximum to 8, depending on what WebKit really sends (counted in phase 2). It helps CPython too (30 test_socket failures). `sys/socket.h`'s comments, stale about pairs, are corrected with it |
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
  - ICU's data is ~30 MB (~12 MB once cut). Linked into each program it would be three copies. It is better as one file in the package, opened read-only and mapped (`udata_setCommonData` from a mapping).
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
| 2 | libc and kernel: SCM_RIGHTS, sockets through posix_spawn, SHM_ANON with read-only handles, `MAP_FIXED` within a reservation, the small WTF arms; TLS for GIO (decision 2) | host tests and a boot test that passes a shared-memory descriptor and a socket between two programs; GIO fetches an HTTPS page on TheTaaJ | 10-15 days, partly alongside 1 |
| 3 | JavaScriptCore alone: `OS(TAAJ)`, the allocator (decision 9), the `jsc` shell on LLInt | `jsc` runs a part of JSC's tests and of test262 in a boot; GC thread suspension stressed; LLInt's speed measured against Linux | 4-8 days |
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
2. **TLS: our own GIO backend over `taaj/tls.h`.** TLS 1.2 and ALPN are added to `tls` first. **No certificate exceptions, ever**: a refused certificate is an error page with no way past it, and no API that skips the check is built or exposed.
3. **Builds:** WebKit builds may use `-j4` under a memory cap (MemoryMax about 12G), only while no QEMU or test run is going (no `qemu-system` process). Otherwise `-j2`.

Taken by the lane's coordinator, on this note's recommendations:

4. **Static first**; a shared `libWPEWebKit.so` once phase 5 works.
5. **The no-EGL patch** for the CPU path in phase 4.
6. **The UI program carries `net`** for the Network process alone, by the init-checked mechanism `carries build-code` uses, with a security review of its own.
7. **NetSurf stays** as the small browser with no JavaScript.
8. **The allocator: (a), libpas with Gigacage.** The kernel's reservation limit is raised (or an aligned reservation is offered) in a TheKernel commit on `webkit-1`, with kernel tests.

The host tools (Ruby, unifdef, Meson, autoconf, automake) are the user's to install. Until they are there, the work is phase 2's libc and kernel gaps, and the ports that build with CMake alone.
