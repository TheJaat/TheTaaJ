# cxx-paths-1: no build-machine paths in the C++ runtime, its programs, or LLVM for TheTaaJ

*Journal entry #1188 · MaK-WSL, 2026-12-22. On `clang-manifest-1` (on `shlib-13`), unmerged. The leak selfbuild-5's journal (origin's `selfbuild-5`, Bugs 5) found and left: "the C++ port's libunwind keeps two source paths". Built on a development-only day: host builds and checks only. Files: `tools/build-cxx.sh`, `Makefile` (`paths-check`, `aarch64-paths-check`).*

## Why

privacy-paths-1 made sure no TheTaaJ program says where it was built: not the builder's home directory, not where the tree is (`make paths-check`). It looked at the kernel, the Rust programs, libc.a, libc.so and a C program, not at C++. `tools/build-cxx.sh` compiles libunwind, libc++abi and libc++ by their full paths with no prefix map, and their checks write `__FILE__` into the library: every program linked with `libc++.a` carried them - the C++ programs, clang, ld.lld and the rest of LLVM for TheTaaJ, and (through libunwind's objects) every Rust program built with TheTaaJ's std.

## What changed

- **`build-cxx.sh` maps the paths** as `tools/rustc-remap.sh` maps Rust's: `-ffile-prefix-map=$HOME=~ -ffile-prefix-map=$ROOT=.` (only the tree's map if `HOME` is unset or `/`). A source in the tree is then named `ports/llvm/libunwind/src/DwarfParser.hpp`. The longest prefix wins whichever order they are given in (checked with the host's clang 23.1.5: the same string both ways). The flag is the C++ runtime's own, not in `TAAJ_CXX_BASE`, so LLVM's own compiles see no new flag and are not compiled again.
- **`make paths-check` and `aarch64-paths-check` look at C++ too**: `libc++.a` and `build/cxx/ARCH/bin` (cxxhello, cxxlib, cxxfs), with `cxx64`/`cxx-aarch64` as prerequisites.

## Bugs

1. **Eight of this machine's paths in libc++.a, and in everything linked with it.**
   - *Evidence:* `strings -a build/cxx/x86_64/libc++.a | grep "$HOME/"` - 8: libunwind's `DwarfInstructions.hpp`, `DwarfParser.hpp`; libc++abi's `cxa_demangle.cpp`, `cxa_personality.cpp`, `demangle/ItaniumDemangle.h`, `demangle/Utility.h`, `fallback_malloc.cpp`, `private_typeinfo.cpp`. The same 8, exactly, in `build/llvm/x86_64/bin/clang`, `lld` and `cxxhello` - LLVM's own objects had none.
   - *Cause:* `build-cxx.sh` compiles `$LLVM/...` (an absolute path) with no `-ffile-prefix-map`; the libraries' assertions and `_LIBUNWIND_ABORT` keep `__FILE__`.
   - *Fix:* the prefix maps above.
   - *Proof:* after `make cxx64 cxx-aarch64`, 0 in each `libc++.a` and C++ program (the 8 strings are now `ports/llvm/...`); `make paths-check`: "none of 210 files says where it was built"; `make aarch64-paths-check`: "none of 205 files"; after LLVM's relink, `tools/paths-check.sh build/llvm/x86_64/bin build/llvm/aarch64/bin`: none of 12.

## LLVM for TheTaaJ: linked again, not compiled again

`make llvm64 llvm-aarch64` (under the LLVM build lock): `build-llvm.py` compiles a file again only when its source, a header it read, or its flags changed - none did (`build-cxx.sh` copies libc++'s headers only where their words changed) - and links a tool again when a library it names is newer. So the twelve tools (clang, lld, llc, llvm-ar, llvm-mc, llvm-tblgen; both CPUs) were linked again with the new `libc++.a`: 65 s, exit 0, not a compile. Each is now path-free (above).

## Tests

- `make cxx64 cxx-aarch64` (flock on the LLVM build lock; 25 min, most of it waiting for the lock): exit 0, no warnings.
- `strings` on each `libc++.a` and C++ program: 0 of this machine's paths, the 8 sources now tree-relative.
- `make paths-check`: none of 210 files; `make aarch64-paths-check`: none of 205.
- `make llvm64 llvm-aarch64`: linked again only, 65 s; `paths-check.sh` on both `bin/`: none of 12.

## Not done

- **rustc and cargo for TheTaaJ** are linked with `libc++.a` and libunwind's objects too. Their link is recorded by a hash of libc.a, libc++.a and libunwind (`build-rustc.sh check-libs`), which says now that `make rustc64` must link rustc again - as it already did before this change (libc.a changed in shlib-13, and earlier): `rustc64-test` refuses a rustc linked with other libraries. Not done on a development day; it happens at the next `make rustc64`/`rustc-aarch64` (a link, step d).
- **Rust programs with TheTaaJ's std** (`rusthello`) take libunwind's objects from `build/cxx/ARCH/obj/unwind` (`Makefile`, the std build): path-free from their next build. `paths-check` does not look at them (`std64`'s build is not a prerequisite there).

## The goals

Safe and private: a program built on one machine and copied to another says nothing of where it was built, now the C++ ones and LLVM too. Fast to build: the change touches no flag LLVM sees, so it cost a 65 s relink, not the 44-minute compile of all of LLVM.

## Testing note

host builds and checks only (a development-only day):

- `make cxx64 cxx-aarch64` - exit 0, no warnings.
- `make paths-check` - none of 210 files says where it was built.
- `make aarch64-paths-check` - none of 205 files says where it was built.
- `make llvm64 llvm-aarch64` - the twelve tools linked again (65 s), not compiled; `tools/paths-check.sh build/llvm/x86_64/bin build/llvm/aarch64/bin` - none of 12.
- **For the next test night:** `cxx64-test`, `aarch64-cxx-test`, `clang64-test`, `aarch64-clang-test`, `llvm64-test` (the tools linked again); `make rustc64 rustc-aarch64` before `rustc64-test`.
