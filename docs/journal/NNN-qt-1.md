# qt-1 (K275): Qt 6.8 on TheTaaJ - qtbase built static (Core, Gui, Widgets)

*Journal entry · TheJat-WSL, 2026-12-26. On stack-night-1. TheTaaJ only (TheKernel unchanged): `tools/build-qt.sh`, `ports/qt/` (new: the pin, `qtbase-taaj.patch`, `cmake/Platform/TheTaaJ.cmake`), the `Makefile` (`qt64`), libc (`limits.h`, `unistd.h`, `system.rs`: SYMLOOP_MAX, `_POSIX_PIPE_BUF`). The first of the branch's steps: the platform plugin and a demo come next.*

## Step 0: what was there (no rework)

- **The item.** K275's row (docs/items/era-19.md) ends "later, GTK or Qt ported onto the display (after K216, K230)"; `docs/app-guide.md`, journals 414 and NNN-k275-capi-1 say the same and nothing more. No branch named gtk or qt; no port of either.
- **The choice was the user's**, asked after this survey (2026-12-26): **Qt 6 first, GTK later; Qt 6.8 LTS; static linking first; a native platform plugin** (not a Wayland shim). Popups and child windows stay out of the window protocol for now (K233, to be agreed with MaK-WSL).
- **What Qt could stand on:** libc's `taaj/window.h` (pixels, damage, frame pacing, Linux key codes with up and down, pointer, wheel, the clipboard's text; no descriptor for poll, no popups, no pointer shapes); libc++ (tools/build-cxx.sh); the host's CMake and ports/ninja; TheTaaJ's fonts in `/fonts`, `/fonts/sans` (DejaVu Sans whole), `/fonts/serif`. No FreeType, HarfBuzz, fontconfig, cairo, pixman, GLib, PCRE2 port - Qt bundles its own of each it needs, which is why Qt is the cheaper first toolkit (GTK needs ~12-15 library ports).
- Mesa (mesa-1..3) and named Unix sockets (unix-named-2) are unmerged: not used here.

## Step 1: qtbase built static for TheTaaJ

`make qt64` (tools/build-qt.sh):

1. qtbase 6.8.3 (the 6.8 LTS's last open-source release), downloaded once into host-tools/, checked by SHA-256 (the release's .sha256 and md5sums.txt agree), unpacked, `ports/qt/qtbase-taaj.patch` applied.
2. Qt's tools for the host (moc, rcc, uic, qlalr, qvkgen, syncqt, qtpaths): QtCore alone, built with the system's compiler and CMake and a ninja from ports/ninja, installed in build/qt/host (69 MB). Kept across new patches (the patch touches TheTaaJ's side only).
3. qtbase for TheTaaJ with the host's CMake and a toolchain file: `CMAKE_SYSTEM_NAME TheTaaJ` (ports/qt/cmake/Platform/TheTaaJ.cmake on the module path: static only), clang with TAAJ_CXXFLAGS, ld.lld with libc++.a and libc.a, mkspec `taaj-clang`. Core, Gui, Widgets; the bundled FreeType, HarfBuzz, libpng, PCRE2, zlib; GIF and ICO readers; OpenGL, Vulkan, D-Bus, ICU, GLib, network, SQL, XML, printing off; `QT_QPA_DEFAULT_PLATFORM=taaj`. 910 steps at -j6, ~25 minutes; installed in build/qt/x86_64/qt (85 MB: 11 static libraries, headers, CMake packages); the 1 GB build tree removed.

The patch (all `__TAAJ__`/new files): `Q_OS_TAAJ` in qsystemdetection.h (Qt refuses an unknown OS); the mkspec `taaj-clang` (Haiku's, without System V IPC); sha3's brg_endian.h without glibc's byteswap.h.

**Every libc gap the build hit**, and what was done:

| Gap | Where | Done |
|---|---|---|
| `_SC_SYMLOOP_MAX` | qtimezoneprivate_tz.cpp | **fixed**: `SYMLOOP_MAX` 40 in limits.h, `_SC_SYMLOOP_MAX` (173, Linux's) answered 40 by sysconf - what the file service follows (status.rs's SYMLINKS_MAX) |
| `_POSIX_PIPE_BUF` | qprocess_unix.cpp | **fixed**: 512 in limits.h (POSIX's least) |
| `byteswap.h` | 3rdparty/sha3 | patched in Qt: glibc's header, not POSIX |
| `Elf64_Ehdr`, `Elf64_Shdr`, `Elf32_Nhdr`, `ELFCLASS*`, `EM_*` | qelfparser_p.cpp (QLibrary's plugin reader) | not fixed: QLibrary off (static: no plugin is loaded from a file). libc's elf.h has program headers only; a shared Qt will need the rest |
| `vfork` (and fork for QProcess) | qprocess_unix.cpp | not fixed: QProcess off - TheTaaJ starts programs by posix_spawn; Qt 6.8's QProcess has no posix_spawn path |
| `statvfs64`, `stat64` | qstorageinfo_unix.cpp, posix qplatformdefs | large-file names off (off_t is 64 bits) |

Nothing else was missing: the whole of QtCore, QtGui and QtWidgets compiled against TheTaaJ's libc.

## Bugs

1. **A configure with wrong arguments removed the installed Qt** (the script rebuilds from nothing when its toolchain changes - as the CMake port's does). A run lost, no damage; for whoever runs the script by hand: use `make qt64`.

## Tests

- `make qt64`: the whole build from a fresh tree (download, host tools, qtbase): 910 steps, 11 static libraries.
- The libc constants are headers and one sysconf answer, with no host test of their own (system.rs has none): proved by Qt's time zones and QProcess's headers compiling against them, and in the next step's boot.
- `make quickboot64-test`: passed.

## Testing note

```
make qt64
```

By hand: `make qt64`; then `ls build/qt/x86_64/qt/lib`: libQt6Core.a, libQt6Gui.a, libQt6Widgets.a and the bundled libraries.

| Look for | You should see |
|---|---|
| `make qt64`'s last line | `QT      .../build/qt/x86_64/qt: 11 static libraries (62M)` |
| `build/qt/host/libexec` | moc, rcc, uic for the build machine |

Reviewed: the whole diff read as a reviewer would - the script's stamps (a new patch unpacks again, the host's tools kept; a new libc configures again), nothing of the host's found (the find root a directory that does not exist), the libc constants against what the file service does (40 links). Found: nothing beyond Bug 1.

## Not done

- **The platform plugin** (ports/qt/qpa, Qt's windows as the display's), a widgets demo and its boot test: the next step on this branch.
- QProcess (needs a posix_spawn path in Qt), QLibrary and a shared Qt (elf.h's headers, K216), Qt Network, AArch64, GTK.
- The LGPL with static linking: a program shipped must come with its objects or source for relinking (ports/qt/UPSTREAM).
