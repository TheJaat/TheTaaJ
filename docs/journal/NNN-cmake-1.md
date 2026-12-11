# CMake on TheTaaJ (cmake-1)

*Journal entry #NNN · cmake-1, written on TheJat-WSL on the night of 2026-12-09 to 10. K263's second step, in the `ci` lane; stacked on ninja-1 (K263's first) and on python-1, whose `sys/param.h` CMake needed. Repos: TheTaaJ and TheKernel (the boot test).*

## Why

Most C and C++ projects build with CMake, LLVM's among them. ninja-1 brought Ninja, the build tool CMake writes for. This branch brings CMake itself. On TheTaaJ it now configures a C project with TheTaaJ's own compiler, writes its Ninja build, and the program it builds runs.

## What it is

**CMake 4.2.3, the cmake CMake's own bootstrap builds first** (`ports/cmake`, `tools/build-cmake.sh`):
- **What is in it:** CMake's own sources, kwsys, a small libuv, librhash, jsoncpp, and the Ninja generator. That cmake:
  - configures projects;
  - writes their builds;
  - runs scripts (`-P`) and `-E` commands.
- **What is not:** curl, the archive libraries, ctest, cpack and the full libuv. It is about 7 MB on each CPU.
- **How it is built:**
  1. The release is downloaded once into `host-tools/` and checked against its SHA-256 (the release's own `SHA-256.txt`).
  2. It is unpacked into `build/cmake/` and changed by `ports/cmake/cmake-taaj.patch`.
  3. CMake's `bootstrap`, cut before it compiles anything, runs on the host. It writes the configured headers and a `build.ninja` of every source, and needs a host ninja, built from `ports/ninja`.
  4. That `build.ninja`, with TheTaaJ's flags, ld.lld, libc++ and libc in place of the host's, builds `build/cmake/ARCH/cmake`.

  The bootstrap's checks are of the host's library. The two that differ on TheTaaJ are set by the script.
- **Installed by `tools/put-cmake.sh`:** `/bin/cmake`, with its modules and templates in `/share/cmake-4.2`, where it looks for them as an installed cmake does.

**The patch**, every part under `__TAAJ__`:

| File | What |
|---|---|
| libuv's `process.c` | A program started with `posix_spawn`, through the path libuv has for macOS: its file actions do what a forked child would. TheTaaJ has no fork. A child's pipes are pipes (no `socketpair` here). A keyboard's standard input is not handed on (Bugs, 2) |
| kwsys's `ProcessUNIX.c` | Its processes (`exec_program`) by `posix_spawnp` |
| `cmSystemTools.cxx` | This cmake finds its files from `/proc/self/exe`: `<prefix>/bin/cmake`, `<prefix>/share/cmake-4.2` |
| libuv's `uv-common.c`, `fs.c`, `pipe.c`, `tcp.c` | No interfaces by name (an IPv6 zone is ignored); `statvfs` for `statfs`; no socket peer names (`ENOTSUP`) |
| `Modules/Platform/TheTaaJ.cmake` | What CMake knows of TheTaaJ when `uname` says so: static programs, `/bin`, `/include`, `/lib` |

**The C library**, what libuv needed and did not find. Each one is checked:

| Function | What it is | Checked |
|---|---|---|
| `getrusage` (`sys/resource.h`) | `ru_utime` from the kernel's CPU-time clock, as `clock()` and `times()` read it; everything else 0, and `RUSAGE_CHILDREN` all 0 | clib on TheTaaJ: 50 ms of work seen in `ru_utime`, the zeros, EINVAL |
| `sendmsg`, `recvmsg`, `struct msghdr`, `struct cmsghdr`, `CMSG_*`, `SCM_RIGHTS`, `struct linger` (`sys/socket.h`) | `send` and `recv` with the bytes in several buffers. Control data (descriptors over a socket) is refused, since TCP and UDP carry none | unix_test on the host, over its own UDP loopback, gathered and spread; clib: the CMSG macros' sizes as Linux's, control data refused |
| `socketpair` | It fails as it should: AF_UNIX is not here (EAFNOSUPPORT), and TCP and UDP have no pairs (EOPNOTSUPP, as Linux) | both, on the host and in clib |
| `scandir`, `alphasort` (`dirent.h`) | Every entry a filter keeps, copied and sorted | unix_test: the host's names, in the host's order, with a filter and without |
| `SO_SNDBUF`, `SO_RCVBUF` | Named; `getsockopt` refuses them as it refuses every option it does not keep | (constants) |

**tcc**, a bug fixed (Bugs, 1).

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which CMake | The bootstrap's cmake: CMake's own sources and its small libuv, with the Ninja generator | The full CMake, cross-compiled with the host's cmake and a toolchain file. That needs curl, libarchive, zstd, lzma, nghttp2, expat and the full libuv for TheTaaJ, each with its own configure checks that cannot run their test programs here. The bootstrap's cmake is the one that does what a build needs: configure, generate, `-P`, `-E` |
| How it is built | The bootstrap script's configuration on the host, then its own `build.ninja` with TheTaaJ's compilers | The bootstrap script with a cross compiler: it runs what it compiles. CMakeLists with the host's cmake: see above |
| The release's source | Downloaded and checked by its SHA-256, as git's (K260): 157 MB unpacked | In the repository |
| Starting programs | libuv's posix_spawn path (macOS's), enabled for TheTaaJ | A path of our own: libuv's is already the file actions a fork's child would do |
| A child's pipes | `pipe()`, one way, chosen by the direction the child uses it | `socketpair`, which TheTaaJ has no kind of socket for |
| Where cmake finds its files | Beside itself, as an installed cmake: `/proc/self/exe` | The bootstrap's own: the host's build directory, compiled in |
| Socket functions | In `unix.c`, on top of `sendto` and `recvfrom` | In `sockets.rs`: the network lane's file, changed tonight on another branch |
| CMake's `--version` | Not added: `CMAKE_VERSION` in a script says it | Building CMake's documentation code into it (`cmDocumentation`, which the bootstrap leaves out) |

## Bugs

1. **tcc could not link a program that calls nothing in the C library.** Evidence: CMake's first configure on TheTaaJ. "The C compiler identification" and "Check for working C compiler" both failed with `tcc: error: _start not defined`. The host's cross tcc reproduced it with `int main(void) { return 0; }`.
   - Cause: `_start` is in libc.a's first member. tcc takes an archive's member only for a symbol something still needs, and nothing asks for `_start` (ld.lld asks for it as the entry). A program that calls `printf` pulls in that member by chance; one that calls nothing never does.
   - Fix (`ports/tcc/tccelf.c`): a TheTaaJ executable asks for `_start`, undefined, before the libraries are read.
   - Proof: the empty program links with the host's cross tcc, and CMake's checks pass on TheTaaJ ("Detecting C compiler ABI info - done").
2. **A program started by libuv was refused with EPERM.** Evidence: `'/bin/ninja' '--version' failed with: operation not permitted`.
   - Cause: libuv hands a child its parent's standard input as fd 0 (a `dup2(0, 0)`). On TheTaaJ that is the keyboard, which gives each typed line to whoever asks and cannot be handed on, so spawn refuses it.
   - Fix: a keyboard on fd 0 is not passed down. The child gets no standard input, as every program TheTaaJ starts without one. A file or a pipe on fd 0 is still passed.
   - Proof: the configure step's programs start.
3. **`struct rusage` twice.** My first `getrusage` defined it again in `sys/resource.h`, which had it already, with the `RUSAGE_` constants, for `wait4`. The compiler said so; it is now one definition, its comment saying both.
4. **My test's mistakes:**
   - it asked for `cmake --version`, which this cmake does not have (`CMAKE_VERSION` from a script now says it);
   - it expected the cache entry `CMAKE_C_COMPILER:FILEPATH`, but a `-D` with no type gives `STRING`.

## How I checked it

- **`make libc-test`:** `unix: 340 checks, all the same as the host's or as POSIX says`. New since ninja-1:
  - `sendmsg` and `recvmsg` over the host's UDP loopback (two buffers gathered and spread, the sender's address, one buffer, control data refused);
  - `socketpair`'s two refusals;
  - `scandir` with and without a filter, against glibc's.
- **clib on TheTaaJ** (`tcc64-test`): `for_cmake`, `getrusage` and the CMSG macros.
- **`cmake64-test`** (new, `kernel64/scripts/cmake-test.sh`). On TheTaaJ, in `/proj`:
  - `cmake -P` computes arithmetic, strings, a regular expression, a list, a file written and read, and its version 4.2.3; it says it is on TheTaaJ with its files in `/share/cmake-4.2`;
  - `cmake -E`: `make_directory`, `copy`, `sha256sum` (the host's sum), `echo`;
  - `cmake -G Ninja` with `/bin/tcc`:
    - "The C compiler identification is TinyCC";
    - "Detecting C compiler ABI info - done": CMake built a project of its own with ninja and tcc;
    - "Build files have been written to: /proj/out";
  - `ninja -C out` compiles both files and links; `out/prog` says `prog: 42`;
  - a second `ninja` has no work; after `util.c` changed, `util.c` alone is compiled again, and linked;
  - its `build.ninja` and `CMakeCache.txt` are read off the disk.
- AArch64: the same test, `aarch64-cmake-test`, under TCG.
- The boot tests touched-parts names, and tcc's (`tcc64-test`, `aarch64-tcc-test`, `make64-test`), for the change to tcc.

## Not done

- **The rest of CMake:** curl (`file(DOWNLOAD)`), the archive libraries (`tar`, `cpack`), ctest, cpack and the full libuv (threads). Each is a port of its own. The next step is the full libuv (its thread pool, on TheTaaJ's threads), then CMake built by this cmake, as CMake's bootstrap does.
- **`cmake --version` and `--help`:** CMake's documentation code, not in the bootstrap's cmake.
- **C++ projects under CMake on TheTaaJ:** this test is C with tcc. TheTaaJ's clang (entry 340) is the compiler for C++ there, which is the next test.
- **Static libraries** (`add_library(... STATIC)`): TheTaaJ's archiver is `tcc -ar`, and CMake looks for an `ar`. A `CMAKE_AR` in `Platform/TheTaaJ.cmake`, or an `ar` program, next.
- **getpeername:** the library keeps no socket's peer (the network lane's `sockets.rs`).
- **A manifest for cmake** (`user/manifests`): the test gives it what it needs with `with programs`.

## Testing note

- `make libc-test`: "unix: 340 checks, all the same as the host's or as POSIX says".
- `make cmake64-test`: "cmake on TheTaaJ (x86_64) configured a project with tcc (TinyCC), ninja built it and it ran; cmake -P and -E too", then "cmake64-test passed".
