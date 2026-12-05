# LLVM 23 on TheTaaJ, for rustc

*Journal entry #NNN · J14 (Era 9, step E; for R4, rustc on TheTaaJ), in a branch (`llvm-23b`): the paused `llvm-23` with main merged in, finished. Written on TheJat-WSL/ci, the night of 2026-12-04 and the morning after, the user asleep, then awake: "skip for the AArch and do for the x86".*

## Why

rustc 1.100.0 is built with LLVM 23.1.5 and refuses any LLVM older than 21 (Era 9, R0's findings). TheTaaJ's port was LLVM 18.1.3 (entries 073–076). For rustc to run on TheTaaJ (J21), its LLVM must be there first. The same release also brings clang and lld 23, the C compiler and linker that build the C library, the C programs and the bootloader's C, at rustc's own LLVM version (R6).

## What it is

- **LLVM, Clang, lld and the C++ runtimes, 23.1.5, as upstream** (`ports/llvm`, by `tools/import-llvm.sh`), with LLVM libc's shared headers that libc++'s `from_chars` and LLVM's APFloat include. TheTaaJ's changes are in commits of their own.
- **A host LLVM 23** (`tools/build-host-llvm.sh`, in `host-tools/llvm-23.1.5`): libc++ 23 needs clang 21 or later to build. It builds with ninja, or CMake's Makefiles where there is no ninja (TheJat-WSL), and its tools come first on the Makefile's PATH. `llvm-tblgen` is always its own (`override`): the night runner passes LLVM 18's on the command line.
- **The port redone for 23**:
  - libc++'s 0/1 configuration macros;
  - its locale support for TheTaaJ (`libcxx/include/__locale_dir/support/taaj.h`);
  - ExponentialBackoff seeded from the clock rather than `random_device`;
  - the clang libraries, ARM and PowerPC target descriptions and siphash that 23 needs;
  - `build-llvm.py` (its jobs from `LLVM_JOBS`), `build-cxx.sh`, `put-llvm.sh` for 23's layout.
- **C++ on real ELF thread-local storage**: `-femulated-tls` is gone. libc++abi's `__cxa_thread_atexit` is built for TheTaaJ, so `thread_local` objects' destructors run (clang and lld 23 did not link without it).
- **The C library, for libc++ 23 and clang 23**:
  - `fenv.h` and `fenv.c` (main's, from jx-fenv);
  - `locale_t` as one `struct __locale_struct`, with `uselocale`'s per-thread slot in the Rust thread record;
  - `setsid` (main's, std-1's);
  - `time_t` and `clock_t` defined once (sys/types.h and time.h);
  - `setbuf`, which libc++ 23's `<fstream>` uses.
- **zlib on clang's disk** (`put-llvm.sh`, J56).
- **x86_64 now; AArch64 later (J110)**: the user's choice, to reach rustc sooner. LLVM 23 for AArch64 is a new item. Until it is done, `llvm-aarch64` is out of the shared builds and `aarch64-clang-test` and `aarch64-llvm-test` out of `make test64`; both still run alone. The C++ runtimes are 23's on both CPUs, and AArch64's C++ and std tests run as before.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which LLVM | 23.1.5, rustc 1.100.0's own | 21, the oldest rustc takes: rustc's LLVM and TheTaaJ's would differ, and so would their output |
| Building it on the host | A host LLVM 23 of our own build | The distribution's clang 18: libc++ 23 does not build with it |
| `llvm-tblgen` | `override`: 23's, whatever the command line | Trusting the command line: the night runner, and anyone with LLVM 18's env.sh, would give 18's to 23's .td files |
| AArch64 | Later, as J110 (the user, 2026-12-05) | Now: 2-3 hours of building before rustc's step can start, for a CPU J21 does not need first |
| Thread-locals in C++ | Real ELF TLS | Emulated (`__emutls`): what clang 23 and lld 23 themselves need is the real kind |

## Bugs

Found as the x86_64 tests ran on TheTaaJ, the morning of 2026-12-05:

- **`llvm-tblgen` from the command line** (above): the first run gave LLVM 18's, and `llvm64-test` refused it, rightly ("the host's clang ... is not LLVM 23.1.5"). It is `override` now.
- **Two variables set and never read**, in `sed.c` (`ahead_file_ended`) and `awk.c` (`fields_valid`). clang 23's `-Wunused-but-set-global` saw them; 18 did not. Then every C file was compiled with clang 23 for both CPUs, and no other turned up. The tools check is unchanged: 690 cases.
- **cxxlib's "a locale there is not"** was `de_DE.UTF-8`, which libc++ 18 refused by itself. libc++ 23 asks the C library's `newlocale`, which takes any UTF-8 name as `setlocale` does (J87: TheTaaJ's UTF-8 locale, whatever language it names). The test now asks for `de_DE.ISO-8859-1`, which is not there, and checks the UTF-8 one is taken, as the C library says.
- **clang 23 colours its diagnostics** on TheTaaJ's terminal, as on any. `clang-test.sh` reads its log without the escapes now.
- **clang 23 words a failed link differently**: "linker command failed with exit code 1" (18: "ld.lld command failed ..."). The test takes 23's.
- **A new tree built libc++ 23 with clang 18** (the night runner's first run of this branch: "attribute '__visibility__' is not supported by '#pragma clang attribute'", in libc++'s first header). The Makefile puts the host LLVM 23 first on PATH only if it is there when the Makefile is read, and nothing built it first; my own tree had it, so my runs never showed it. Now `make test64` builds it as its step 0, in a make of its own, so every step after it finds it; and a C++ build without it says "make host-llvm first".
- **The second night run's first try** (the host LLVM 23 now built first, in a new tree), three more, each only a new tree could show:
  - **The host's own tests had no sanitizer runtimes.** `tools-check` and `libc-test` build programs for the host with ASan and UBSan, and LLVM 23, first on PATH, has no compiler-rt ("cannot find libclang_rt.asan.a"). Those tests need nothing of 23's - they compare with glibc and GNU's tools - so their recipes get the PATH without LLVM 23 (`SYSTEM_PATH`): the system's clang. The first try of that took PATH as the make found it - and a make started by a make (each of test64's steps) found LLVM 23 in it already, from the make above, so the third run failed the same way. `SYSTEM_PATH` is now PATH with LLVM 23's directory taken out, tried in a make started by a make. Building compiler-rt into the host LLVM would have added more hours to every new tree.
  - **libmake's count**: tcc builds `fenv.c` on TheTaaJ now, and `libc-make-test.sh` still said 58 files (19 and libm's 39); now 59. `tcc-test.sh` compares `fenv.o` with the host's too.
  - **std's build asked the network**: cargo, building std again for this branch's headers, went to update the crates.io registry and the download failed. std-1's journal says it downloads nothing; it did not - it found the registry cached, and the network up. Now `--offline`, so it is true.
- Before tonight, on the way (the earlier commits): `setbuf` missing, `__cxa_thread_atexit` not built for TheTaaJ, and two definitions of `setsid` after main's std-1 came in (main's kept).

## How I checked it

- **Host**: LLVM 23.1.5 built for the host; TheTaaJ's x86_64 tools (clang, lld, llc, llvm-mc, llvm-tblgen) built with it; every C file compiled with clang 23, both CPUs, `-Werror`; `make tools-check`, 690 cases.
- **Boot**, x86_64 unless said:
  - `llvm64-test`: LLVM's tools run on TheTaaJ, their output as the host's;
  - `clang64-test`: clang on TheTaaJ wrote every object, the assembly and the preprocessed C byte for byte as the host's clang 23; ld.lld linked the 11 C programs byte for byte as the build's own; clang compiled and linked chello in one, starting ld.lld itself;
  - `cxx64-test` and `aarch64-cxx-test`: the C++ runtimes 23, `c++: 73 checks, all passed`;
  - `std64-test` and `aarch64-std-test`: rusthello's 28 checks;
  - `tcc64-test` and `boot64-test`.
- Then `make test64`.

## Not done

- **J110, LLVM 23 for AArch64**, and its two tests back in `make test64`.
- **J21, rustc on TheTaaJ**: this entry gives it its LLVM.

## What I learned

A new compiler is also a new reviewer. clang 23 found two dead variables that clang 18 had passed for a year, and its colours and wording broke two tests that had quietly assumed the old ones. Each was small, but there were enough of them that running every C file through the new compiler at once was faster than letting the boots find them one by one.

## Testing note

Start: `make run64`, after `make llvm-put` (clang, ld.lld and LLVM's tools on the run disk)

| Type | You should see |
|---|---|
| `clang --version` | `TheTaaJ clang version 23.1.5`, `Target: x86_64-unknown-taaj` |
| `with programs clang @cflags @lflags libc/programs/chello.c lib/libc.a -o chello3` | (nothing; then `chello3` says hello) |

Automated: `make llvm64-test clang64-test cxx64-test`; AArch64's LLVM tests run alone (`make aarch64-clang-test`), J110.
