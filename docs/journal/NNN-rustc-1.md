# rustc on TheTaaJ

*Journal entry #NNN · J21 (Era 9, R4), in a branch (`rustc-1`) on top of `llvm-23b` (entry 340). Written on TheJat-WSL, 2026-12-05, the user awake and saying "next".*

## Why

Most of TheTaaJ is Rust, and Era 9's milestone is TheTaaJ building itself. LLVM, clang and lld already run there (entries 073–076, and 340 for LLVM 23), and so does Rust's std (J15, J16). The missing piece was the compiler itself: the real `rustc`, not a substitute, writing the same bytes there as on the host.

## What it is

- **rustc 1.100.0, built for x86_64 TheTaaJ by `tools/build-rustc.sh x86_64`**: the release's source tarball (checked by its SHA-256), downloaded once into `host-tools/`, with TheTaaJ's changes from `ports/rustc`, built with the release's own `x.py`. One static program of 178 MB, with LLVM linked in.
  - a. stage 1 on the host, and std for `x86_64-unknown-taaj`;
  - b. LLVM's 71 libraries rustc needs, cross-compiled for TheTaaJ by `tools/build-llvm.py` (`lib:NAME`, new), and laid out where rustc's build looks for them, with an `llvm-config` that answers for them (`ports/rustc/llvm-config-taaj.in`);
  - c. TheTaaJ's C library, libc++ and libunwind, where the linker finds them;
  - d. the stage 2 compiler with `--host x86_64-unknown-taaj`.

  Every warning but one stops the build. The exception is "dropping unsupported crate type dylib", which is expected because TheTaaJ has no dynamic libraries.
- **TheTaaJ's changes to the release** (`ports/rustc/rustc-taaj.patch`, 45 files):
  - the targets `x86_64-unknown-taaj` and `aarch64-unknown-taaj` in `rustc_target`;
  - std's (J15) patch;
  - `rustc_driver` as an rlib, so that rustc is one program (R0);
  - the sysroot found from `current_exe` (there is no `dladdr`);
  - libunwind linked by the unwind crate;
  - bootstrap told about the target (stage 0 does not know it; no host linker, no rpath, libc++ rather than libstdc++);
  - six vendored crates given a `taaj` case: getrandom 0.2, 0.3 and 0.4, tempfile, libloading, ctrlc.

  The libc crate for TheTaaJ is the one std uses (`ports/rust`), its module still generated from TheTaaJ's headers by `tools/rust-libc-taaj.py`.
- **`make rustc64-test`** (`scripts/rustc-test.sh`), on TheTaaJ:
  - `rustc -vV`;
  - TheTaaJ's own `taajfs` crate (11021 lines, core and alloc only) compiled for `x86_64-unknown-none` at `-C opt-level=3`, against the release's own core, alloc and compiler_builtins;
  - the rlib compared with what rustup's rustc 1.100.0 writes on the host from the same files.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which rustc | The release, built by its own `x.py` | A rustc of our own build scripts: x.py knows the thousand details (stage 0, std's features, LLVM's options) that make its output the release's |
| What to compare with | rustup's rustc 1.100.0, the official build, with its own libraries on TheTaaJ too | Our own stage 1 on the host: same source, but a mistake in our build would be in both |
| rustc's LLVM for TheTaaJ | `tools/build-llvm.py` (TheTaaJ's own, J14), libraries only | LLVM's CMake: it does not know TheTaaJ ("Generic" system), and the port already builds the same LLVM without it |
| Threads in rustc's LLVM | On (`LLVM_ENABLE_THREADS=1`, for rustc's build only) | Off, as TheTaaJ's clang and llc are built: rustc runs LLVM on its own threads and refuses an LLVM without them |
| The release's tree | Unpacked under `host-tools/`, made again when any input changes (a stamp) | Kept in the repository: 4.5 GB |

## Bugs

- **rustc refused LLVM**: "LLVM compiled without support for threads". `rustc -vV` never starts LLVM, so it passed; the first compile panicked. TheTaaJ's LLVM had been built single-threaded on purpose (entry 073). rustc's is now built with threads, and it compiled at once: TheTaaJ's pthreads and libc++'s threads (J16) were enough.
- **The same code, a different crate hash.** On the first byte-for-byte check, every object file matched the host's, but the metadata did not. The host's held its working directory, once per source file, while TheTaaJ's shell runs programs in `/`. The host now compiles from `/` too. A 16-byte hash still differed: rustc records a remapped path as remapped and hashes it so. The host remapped its paths to `/src/taajfs` and TheTaaJ did not. Now both do, and the files match.
- **LLVM said the wrong version.** In each bitcode module's symbol table, LLVM writes its version and commit. The release's is `23.1.5-rust-1.100.0-stable 0a5579eb…`, rust-lang/llvm-project's commit, which the source tarball does not record. Ours said TheTaaJ's own commit: LLVM's CMake found TheTaaJ's git checkout around the unpacked tree. TheTaaJ's LLVM said `23.1.5`, with neither the suffix nor a commit. Both now say the release's: `build-config` in `bootstrap.toml`, and `LLVM_VERSION_SUFFIX`/`LLVM_REVISION` for `build-llvm.py`. Our stage 1 with rustup's libraries is now rustup's rustc byte for byte, on the host too.
- **The release's rlibs hold only a stub of their metadata**; the rest is in the `.rmeta` file beside each. Both go on the disk.
- **Three that only a fresh checkout showed** (the rule since llvm-23b's night):
  - rustc's `build/` did not exist yet when the first step's log was written there;
  - the caller's `HOST_CXX` (from the LLVM 18 environment the byte-for-byte tests use) gave Rust's LLVM clang for C++ and gcc for C, and clang's warning flags then broke gcc. `build-rustc.sh` now clears the compiler variables;
  - `make host-llvm cxx64` in one make built libc++ with clang 18: the Makefile puts LLVM 23 on PATH only if it is there when make starts. `test64.sh` already runs the two apart.
- **Fixed in the generator, for std too** (`tools/rust-libc-taaj.py`): `uintN_t` written as Rust's `uN`; values past a signed type's top; constants the libc crate already defines in its shared modules, now asserted equal rather than defined twice; pointer-typed names left to the manifest (`SIG_DFL`, `MAP_FAILED`).

## How I checked it

- **Host**:
  - `tools/build-rustc.sh x86_64` in a fresh checkout (TheTaaJ-fix): from nothing, about 25 minutes, under a guard that pauses the build when C: runs low;
  - our stage 1, given rustup's libraries for `x86_64-unknown-none`, compiles taajfs byte for byte as rustup's rustc 1.100.0.
- **Boot**: `rustc64-test`:
  - `rustc -vV` says what the host's says, its host aside;
  - taajfs compiled there in 2.41 s (0.87 s on the host), 2340404 bytes, rustup's rustc's byte for byte.

## Not done

- **AArch64**: the target is there (`aarch64-unknown-taaj`), but rustc for it waits for J110 (LLVM 23 for AArch64).
- **A sysroot of TheTaaJ's own**: the test uses the release's libraries for `x86_64-unknown-none`. Building them on TheTaaJ is part of J22/J25.
- **rustc has 41219 sections**: `user/cxx.ld` does not merge `.gcc_except_table.*`. It runs, but the file is bigger than it need be.
- **No cargo**: J22 drives rustc from a Makefile.

## What I learned

"Byte for byte" can be met only after everything a compiler records about its run has been named: the working directory, how a path was remapped, the output's own name, and the commit of an LLVM the source tarball doesn't record. The code generator matched first time. Each mismatch after that was rustc faithfully recording something that was different, never rustc being wrong.

## Testing note

Automated: `make rustc64-test` (the first build of rustc takes about half an hour and 15 GB; the host needs rustup's 1.100.0 with `x86_64-unknown-none`: `rustup toolchain install 1.100.0 --target x86_64-unknown-none --profile minimal`).
