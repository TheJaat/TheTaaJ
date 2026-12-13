# The whole of CMake on TheTaaJ: cmake, ctest and cpack (cmake-2)

*Journal entry #NNN · cmake-2, written on TheJat-WSL, 2026-12-11. K263's next step, from cmake-1's Not done; stacked on locks-2 (with cargo-1, the locks and cmake-1 under it), in the `ci` and `libc` lanes. Repos: TheTaaJ and TheKernel (the boot test).*

## Why

cmake-1 brought the cmake that CMake's bootstrap builds first. It configures projects and writes their Ninja builds, but it is not CMake as people use it:
- it has no `--version` or `--help`;
- it has no `ctest` and no `cpack`;
- it can't download or make archives;
- it can't make a static library on TheTaaJ, where there is no `ar`.

The usual next step is the one CMake takes itself: that first cmake builds the whole of CMake from CMake's own CMakeLists. This branch takes that step, cross-compiled on the host.

## What it is

**`tools/build-cmake.sh`, rewritten:**
1. The release is unpacked and patched, as before.
2. CMake's bootstrap, cut before it compiles, configures on the host as before. Then the host ninja builds the **bootstrap's cmake for the host**. That cmake is used only for the next step.
3. That cmake configures **CMake's own CMakeLists for TheTaaJ**, through a toolchain file the script writes (`build/cmake/ARCH/toolchain.cmake`):
   - `CMAKE_SYSTEM_NAME TheTaaJ`, so the patch's `Platform/TheTaaJ.cmake` applies;
   - clang with TheTaaJ's flags, without `-std=` and `-Werror` (CMake chooses each target's standard, and the third-party code is not ours to make warning-free);
   - ld.lld with libc++ and libc;
   - the host's `llvm-ar`;
   - a find root that doesn't exist, so nothing of the host's (libraries, headers, packages) is found.

   CMake's cache gets `CMAKE_USE_OPENSSL=OFF`, `BUILD_TESTING=OFF`, no Qt or curses dialog, and `CMAKE_INSTALL_PREFIX=/`. Every `CMAKE_USE_SYSTEM_*` stays off, which is CMake's default, so CMake builds its own bundled copies:
   - libuv, with its threads;
   - curl, with nghttp2;
   - libarchive, zlib, zstd, liblzma and bzip2;
   - expat, jsoncpp, librhash and cppdap.

   Ninja then builds `cmake`, `ctest` and `cpack`: static and stripped, about 13.6 MB, 14.9 MB and 13.7 MB on x86_64.

   The configuration is rerun when the toolchain file changes or `libc.a` is newer than the build, because CMake's checks read libc's headers.
4. cmake-1's step 3, the bootstrap's cmake built for TheTaaJ, is gone: the whole CMake replaces it.

**`ports/cmake/cmake-taaj.patch`**, three parts added to cmake-1's:
- **libuv's sources for TheTaaJ** (`Utilities/cmlibuv/CMakeLists.txt`): as QNX's, they add POSIX's poll and clock, with no file events and no process title. `include/uv/unix.h` gives `__TAAJ__` the POSIX platform header.
- **`unix/udp.c`:** no source-specific multicast (as QNX), and no peer name, as cmake-1 did for tcp.c and pipe.c.
- **`Source/cmSystemTools.cxx`:** cmake, ctest and cpack take their own path from `/proc/self/exe` (argv[0] has no path on TheTaaJ). They then find their files as installed programs do: `/bin/cmake`, so `/share/cmake-4.2`. cmake-1's branch for a bootstrap cmake on TheTaaJ, with its `CMAKE_TAAJ_DATA_DIR`, is gone along with that build.

**`Modules/Platform/TheTaaJ.cmake`: static libraries.** If CMake finds no archiver (TheTaaJ has no `ar`), tcc is the archiver, with tcc's options:
- creating is `tcc -ar rcs <TARGET> <OBJECTS>`;
- there is nothing to finish, since tcc writes the symbol table itself;
- appending fails with a message instead of losing the archive (see Design decisions).

A cross build that has an `llvm-ar` keeps it.

**libc** (my lane), for what CMake's bundled code needs:
- `pthread_atfork`: taken, never called (there is no fork). FindThreads requires it.
- `id_t` in `sys/types.h`, where POSIX puts it. It was only in `sys/wait.h`.
- `<memory.h>`, the old home of `memcpy` and friends (kwsys).
- `struct hostent` in `netdb.h`, as a type only (curl). There is no `gethostbyname`.
- `<net/if.h>`: `if_nametoindex`, `if_indextoname`, `if_nameindex` and `if_freenameindex`. TheTaaJ's sockets have no named interfaces, so a name is never found (ENXIO, or an empty list).
- `ttyname` and `ttyname_r`, which give `/dev/tty` for a terminal (libuv's tty.c).
- `ptsname`, which gives NULL with ENOTTY (no pseudo-terminals).

**`tools/put-cmake.sh`** also puts `/bin/ctest` and `/bin/cpack`.

## Design decisions

| Decision | Why |
|---|---|
| Built by CMake, cross, not by hand from a source list | It is how CMake builds itself. CMake's own CMakeLists decides what goes into each library, and our part is a toolchain file and a platform branch. A hand-kept list of hundreds of sources would go stale with each release. |
| The host's cmake is the bootstrap's, from our patched source | It is the brief's "bootstrap cmake you have". It doesn't depend on whether or which cmake the host has (this one has 4.2.3 in /usr/bin, but another may not), and it already knows `Platform/TheTaaJ.cmake`. |
| Bundled libraries, none of the host's | The brief prefers CMake's copies, and it's CMake's default. The host's are for the host anyway; the find root keeps them out. |
| curl built without TLS, rather than left out | CMake can't be built without curl: `CMakeBuildUtilities.cmake` always adds cmcurl. Without TLS, `file(DOWNLOAD)` from `https://` is refused at once ("Unsupported protocol", status 1). That is the clean refusal the brief asks for, and `http://` still goes through TheTaaJ's sockets. |
| `tcc -ar` in the platform file, not an `ar` program | The brief's choice. `tcc -ar` rewrites the whole archive each time, so the append rule fails loudly: losing the objects already archived would be worse. Ninja never uses append; only CMake's Makefile generator does, on long object lists. |
| Missing functions added to libc, not patched around in CMake | They are POSIX's, and the next port will want them too. Where TheTaaJ really can't do the thing (fork, interface names, pseudo-terminals), the functions say so as POSIX lets them. |

## Bugs

- **FindThreads found no threads:** its check program calls `pthread_atfork`, which libc didn't have, so CMake thought pthreads were missing and the configure failed at `Threads::Threads`. libc now has it.
- **libarchive redefined `id_t`:** its check looked in `sys/types.h`, found no `id_t`, and defined one as a macro. That broke `sys/wait.h`'s typedef, in 120 files. `id_t` is now in `sys/types.h`. The configuration had to be redone from scratch, because the check's old answer was cached. That is why the script now configures afresh when `libc.a` is newer.
- **A mistake of mine while rewriting the script:** a heredoc inside my python edit ended at an inner `EOF` line. The rest of the new script then ran in bash with `OUT` empty, including `rm -rf "$BUILD"`, i.e. `rm -rf /build`, and a `mkdir` in `/`. Nothing was harmed: `/build` didn't exist, and `/` isn't writable. I wrote the script with the editor instead. A note for these edits: no shell heredoc inside another one.

## How I checked it

**`make cmake64-test`, extended** (`kernel/kernel64/scripts/cmake-test.sh`, on a 128 MiB disk). Each step is checked in the log:
- `cmake --version`: "cmake version 4.2.3".
- `cmake --help`: its usage ("cmake [options] <path-to-source>") and Ninja among the generators.
- `cmake -P`: cmake-1's script, plus `file(DOWNLOAD https://...)`, which reported `1, "Unsupported protocol"`.
- The project is a static library `util` and a program `prog` linked with it, built by tcc:
  - "The C compiler identification is TinyCC";
  - `[3/4] Linking C static library libutil.a` (tcc -ar), then `[4/4] Linking C executable prog`;
  - `prog: 42`;
  - `CMAKE_AR:FILEPATH=/bin/tcc` in the cache.
- `ctest --test-dir out`:
  - `Test #1: runs ... Passed`;
  - `Test #2: fails ...***Failed`;
  - "50% tests passed, 1 tests failed out of 2", with `2 - fails (Failed)` named, and ctest exited with code 8.
- `cpack -G TGZ --config out/CPackConfig.cmake -B pkg`: "CPack: - package: /proj/pkg/proj-1.0.tar.gz generated." On the host, `tar -tzf` lists `proj-1.0/bin/prog`, `proj-1.0/lib/libutil.a` and `proj-1.0/include/util.h`, and the unpacked `util.h` is the one put on the disk.
- cmake-1's checks still pass: `-E`, the second ninja's "no work to do", and util.c alone rebuilt after a change.

Boot tests, one at a time under the lock, all passed:
- `make cmake64-test` and `make aarch64-cmake-test`: everything above, on both CPUs. On AArch64, cmake is 12.3 MB.
- For the libc additions:
  - `make tcc64-test` and `make aarch64-tcc-test` (clib, with tcc's own libc.a built on TheTaaJ);
  - `make basics64-test`, `make pipe64-test` and `make boot64-test`;
  - `make conformance64-test`: no test that passed before fails. `api/net_if` passes now, with this branch's `<net/if.h>`. A few others pass that tools/conformance-x86_64.txt has as failing, from work already under this branch.

## Not done

- **C++ projects under CMake on TheTaaJ:** TheTaaJ's clang isn't on the image. It comes with the LLVM port, which needs a host LLVM build ("an hour or two") and a cross build of several GB, plus a 177 MB disk of its own. That would have taken C: below the 20 GB floor tonight (it was at 27-28). The next step is a cmake64-test variant on `llvm-put`'s disk, with `project(... CXX)` and clang++.
- **TLS for curl,** so that `file(DOWNLOAD https://...)` works. That needs a TLS library curl knows (mbedTLS or OpenSSL), ported, or TheTaaJ's own TLS behind one of curl's backends.
- **Appending to an archive** with `tcc -ar`, for CMake's Makefile generator with long object lists: it fails, and says so.
- **CMake's documentation** (`--help-full`, the HTML) isn't installed: `CMAKE_DOC_DIR` has nothing in it on the disk.
- **`if_nametoindex` and friends** know no names. If the network service ever names its interfaces, they should ask it.

## Testing note

- `make cmake64` (or `cmake-aarch64`) the first time unpacks the release (157 MB), builds the host's bootstrap cmake (309 files), configures CMake for TheTaaJ (about 30 s) and builds it: about 150 MB under `build/cmake/ARCH/build`.
- If the configuration fails, look at `build/cmake/ARCH/build/configure.log`. The bootstrap's cmake keeps no log of failed checks, so redo the failing check by hand with the toolchain file's flags, as I did for `pthread_atfork`.
- `make cmake64-test` boots once, with about 12 steps typed. Each step's output is between its `== NAME ==` lines in `build/cmake64.log.work/log`.
