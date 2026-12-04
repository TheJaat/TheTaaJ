# libc++'s headers kept: LLVM compiled again only for a real change

*Journal entry #225 · a fix for the night test's time (the `ci` lane, TheJat-WSL). Written by day. No item. Asked for by the user, on the night of 2026-11-29: "faster rebuilds".*

## Why

A night test of a branch took about 24 minutes. About 13 of those went to compiling the LLVM port again (`tools/build-llvm.py`): 2,166 files for x86_64 and 2,163 for AArch64, each time. j86-regex's run: the first boot came at 14 min 38 s, after `CXX 2166 files of LLVM (x86_64)` at 1:40 and `CXX 2163 files of LLVM (aarch64)` at 8:28. j32-fscanf, which changed only `scan.c`, took as long. k26-stack's second run, which compiled nothing again, took 10 min 27 s.

build-llvm.py compiles a file again when a header it read is newer than its object, as it should. Every one of its files reads libc++'s headers, installed in `build/cxx/ARCH/include`. `tools/build-cxx.sh` deleted that directory and copied all 1,022 headers afresh each time it built libc++. And libc++ is built again for any change in `libc/include`, which its rule depends on. So a branch that changed any C header gave every libc++ header a new time, unchanged in content, and all of LLVM was compiled again.

## What changed

`build-cxx.sh` puts the headers together in `include.new`, then copies into `include` only those that are new or whose words changed (`cmp`), and removes any libc++ no longer has. A header that is the same keeps its time, so LLVM compiles again only what a real change reaches: a change to a C header LLVM reads (libc/include is on its include path too), or to libc++'s own.

## Checked

- `make cxx64`, then `touch libc/include/complex.h` and `make cxx64` again: libc++ built again, and 0 of its 1,022 headers newer.
- One line added to `ports/llvm/libcxx/include/version`: only `version` newer. Taken back: `version` as the source has it.
- A stray file in the installed headers: removed.
- `make cxx-aarch64` after the same touch: 0 headers newer.
- `make cxx64-test`: `cxxlib's 66 checks passed`.
- What it saves is for the night: a branch that changes no header LLVM reads should take about 11 minutes, not 24.

## Testing note

| Do | You should see |
|---|---|
| `make cxx64`, `touch libc/include/complex.h`, `make cxx64`, then `find build/cxx/x86_64/include -newer libc/include/complex.h` | nothing |

Automated: the night test (`make test64` builds libc++ and LLVM).
