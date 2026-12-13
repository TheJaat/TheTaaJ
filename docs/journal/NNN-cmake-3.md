# C++ projects under CMake on TheTaaJ, with its own clang++ (cmake-3)

*Journal entry #NNN · cmake-3, written on TheJat-WSL, 2026-12-11. cmake-2's Not done; stacked on cmake-2, in the `ci` and `libc` lanes. Repos: TheTaaJ and TheKernel (the boot test).*

## Why

cmake-2 put the whole of CMake on TheTaaJ, tested with a C project and tcc. Most projects that use CMake are C++, and TheTaaJ has a C++ compiler of its own: clang 23.1.5, cross-built from ports/llvm (entries 075 and 076), with libc++, libc++abi and libunwind (entry 072). This branch makes the two meet. `project(x CXX)` on TheTaaJ finds TheTaaJ's clang++, identifies it, reads its ABI and builds with it, with nothing set by hand.

## What it is

**The patch (`ports/cmake/cmake-taaj.patch`), three new parts:**
- **`Modules/Platform/TheTaaJ-Clang.cmake`,** with `TheTaaJ-Clang-C.cmake` and `TheTaaJ-Clang-CXX.cmake`, which CMake loads by system, compiler and language. TheTaaJ's clang has no defaults of its own (`ports/llvm/taaj/clang-config.txt`: no include directories, no sysroot). Its target is `ARCH-unknown-taaj`, and the driver links that by running `/ld.lld` with `-L/lib -lc`. The platform files add what a program for TheTaaJ needs, as TheTaaJ's own build gives it:
  - `-fno-pic`, and `-mno-red-zone` on x86_64;
  - `-isystem /include`, and for C++, `-nostdinc++ -isystem /include/c++/v1` before it;
  - the linker script, `-T /lib/user.ld` (C) or `-T /lib/cxx.ld -Wl,--eh-frame-hdr` (C++), with `-static -Wl,--gc-sections`;
  - on AArch64, `-z max-page-size=4096` and the 64 KiB segment spacing;
  - for C++, `-lc++` (`CMAKE_CXX_STANDARD_LIBRARIES_INIT`), which comes before the driver's `-lc`.

  They apply only when CMake runs on TheTaaJ (`CMAKE_HOST_SYSTEM_NAME`). CMake's own cross build (cmake-2), which also targets "TheTaaJ", passes everything in its toolchain file.
- **No `PATH`: programs in `/`, then `/bin`.** TheTaaJ's shell and libc's `execvp` look there when `PATH` isn't set, and CMake now does too, in both places it reads `PATH`: `cmSystemTools::GetEnvPathNormalized` (`find_program`) and kwsys's `SystemTools::GetPath`. So `cmake -G Ninja` finds `/bin/ninja`, and `project(x CXX)` finds `/clang++`, with no `-D`.

  A `Platform/TheTaaJ-Initialize.cmake` was tried first, but CMake looks for the build tool before it reads that file (see Bugs).

**`ports/pdpmake/modtime.c`: CMake's Makefile generator with TheTaaJ's `make`.** CMake's Makefiles name targets such as `cmTC_1234/fast` after a program `cmTC_1234` has been made. `stat` of such a name fails with ENOTDIR, which pdpmake took as an error ("can't open ...: Not a directory"). It is now "not there", as for ENOENT, which is GNU make's reading. With that one change, pdpmake drives CMake's Makefiles through a whole build: tried on the host first, then on TheTaaJ. ports/pdpmake/UPSTREAM records the change.

**libc, `system()`:** a command that needs a shell is run by `sh -c`, with `sh` started by name, so it is found in `/` or `/bin`. But `system()` checked only `/sh` first, and refused on a disk with `/bin/sh` alone. That is the case on the CMake test disks, so make's recipes failed with "'&' needs a shell, and there is no /sh". It now checks both.

**libc, `waitpid`/`waitid` with WNOHANG:** if a SIGCHLD has just come, they wait briefly for the child's end to become visible (Bugs).

**`kernel/kernel64/scripts/cmake-cxx-test.sh`** (`make cmake-cxx64-test`, `aarch64-cmake-cxx-test`; both in `TEST64_PARTS`). The disk:
- `/clang` and `/clang++`: one file under two names (`tfstool link`), so the driver is C++'s when started as clang++;
- `/ld.lld`, clang's headers, libc's and libc++'s headers, `libc.a`, `libc++.a`, and both linker scripts;
- cmake, ctest, ninja, make, sh and tcc (the archiver, from cmake-2).

The project is a static library `tally` (counts words into a `std::map`, and throws `std::invalid_argument` when there are none) and a program `count` that uses it. It sorts its arguments with `std::sort` and catches the exception. ctest has two tests on it.

## Design decisions

| Decision | Why |
|---|---|
| Platform files, not compiler defaults built into clang | clang's configuration deliberately has no defaults (entry 075: "a program for TheTaaJ says what it needs"). The platform file is CMake's place for what a system needs, and it changes nothing for clang used by hand or by the test scripts. |
| Clang's own target triple (`ARCH-unknown-taaj`), no `--target` | The driver's TheTaaJ linker (Gnu.cpp, `TaajLinker`) is chosen for an unknown OS, and the code is the same as with `-unknown-none-elf`. Leaving it alone means `clang++ x.cpp` by hand and under CMake are the same compiler. |
| The `PATH` default in CMake's C++ code, not a platform file | CMake looks for the build tool right after it determines the system and before any platform file is read, so only the code that reads `PATH` can know where TheTaaJ's programs are. |
| Both generators: Ninja, and Unix Makefiles with make | The brief: Makefiles if `make` is on the image, and it is (pdpmake). Ninja is the one CMake is used with here, and the faster. Unix Makefiles is CMake's default on a Unix, and a project that says nothing gets it. One small change to pdpmake made both work. |
| WNOHANG's gap covered in libc, not by changing the kernel's order | The order is the kernel's, chosen for entry 105, and the kernel is MaK-WSL's lane. libc's wait costs nothing without a new SIGCHLD, and at most 50 ms with one. It can be taken out once the kernel makes the code visible together with the signal. |
| `clang++` as a second name of `/clang` | Clang picks C++'s driver by the name it is started by; a copy would be another 85 MB on the disk. |

## Bugs

- **`include/c++/v1` was not made:** `tfstool mkdir` makes one level at a time, and `include/c++` didn't exist. The script makes it first.
- **CMake found neither `/clang++` nor `/bin/ninja`:** my first attempt added `/` and `/bin` to `CMAKE_SYSTEM_PROGRAM_PATH` in a `Platform/TheTaaJ-Initialize.cmake`. CMake reads that file after it has looked for the build tool (`cmGlobalGenerator::EnableLanguage`: `FindMakeProgram` comes before `CMakeSystemSpecificInitialize`). So "unable to find a build program corresponding to Ninja". Replaced by the `PATH` default above.
- **pdpmake's ENOTDIR** and **`system()` with only `/bin/sh`:** both above.
- **A hang in ctest: a lost wake-up in the kernel** (not fixed here, not CMake's). In about 1 run in 3, ctest stopped for good after one of its test programs had ended. Both CPUs were idle in the kernel's idle loop. I rebuilt ctest with trace lines in libuv (its SIGCHLD handler, its signal-pipe reader, each `waitpid`, each `poll`) and booted ctest alone, with `--repeat until-fail`:
  - **Normally**, after a child ends: the handler runs (`handler 17`), `poll` returns (the child's output pipe closed, and the signal pipe), the signal pipe is read, and `waitpid` returns the child. That was so for 246 children in three boots.
  - **In the run that hung** (the 17th child, `[process] 83 "/proj/out/count" exited with code 0`), nothing at all followed. The handler never ran, so SIGCHLD never reached the program. The thread blocked in `poll` never woke either, though the pipe it watched had just been closed by the child's end.

  There were three ways ctest could hang here: (1) no SIGCHLD handler line, so the signal never arrived; (2) the handler ran but the signal pipe was never read, which would be libc's or libuv's TheTaaJ glue; (3) `waitpid(WNOHANG)` returned 0, because the exit code was not yet visible. **It was case 1**, with no `polled` line either. A thread blocked in `poll` should have been woken twice: once by the SIGCHLD the kernel sends, which makes `poll` return EINTR, and once by the child's end of the pipe closing. Neither wake-up came. That points at the kernel's wait and wake-up path, MaK-WSL's lane, and not at libc or libuv. Case 3 did not occur in any of the 246 other children. One run of cmake-2's own `cmake64-test` on this branch also hung in ctest, after `[process] 108 "/proj/out/prog" exited with code 1`. It had no trace, so it could have been either this or the WNOHANG window below. The coordinator has the evidence for MaK-WSL: the traced logs, the hang logs and a summary are kept outside the tree in TheTaaJ-WSL's `~/src/cmake-3-trace/`.
- **waitpid(WNOHANG) right after SIGCHLD could find nothing** (case 3 above: real, though not the traced hang). The kernel sends a child's SIGCHLD *before* it makes the child's end visible (`end_current`, kernel64/src/process.rs). Entry 105 chose that order so that a blocked waitid can't return before its handler has run. But a handler that runs on the other CPU in that gap and calls `waitpid(WNOHANG)` gets 0, and nothing tells it again. libuv reaps that way, and so does any program with a SIGCHLD handler. The ctest trace never caught it (246 children). The new clib check `child_signals` (block SIGCHLD, start a child, `sigsuspend`, then `waitpid(WNOHANG)`, 50 times) passed in two tcc64 runs, then failed in a boot64 run: "did not find 1 of 50 children after their SIGCHLD". The fix here is in libc (`none_ended`, spawn.rs):
  - signal.c counts each SIGCHLD as the kernel brings it, blocked or not.
  - A WNOHANG that finds no child waits only if a SIGCHLD has come that no WNOHANG has allowed for yet. It waits for any of the children it asks about to show its end, for at most 50 ms, and normally that takes a few instructions.
  - With no new SIGCHLD, WNOHANG doesn't wait at all.

  I had first written this as a wait after any SIGCHLD and taken it out, since the trace hadn't shown the window. The check then did show it.
- **Ruled out on the way:** SIGCHLD lost for a child that ends before its parent asks to be told (`process_notify`): the kernel signals a late watcher at once (`process::notify_on_end`).

## How I checked it

**`make cmake-cxx64-test`,** each step checked in the log:
- `clang++ --version`: "TheTaaJ clang version 23.1.5".
- `cmake -G Ninja -S . -B out`, with no `-D`:
  - "The CXX compiler identification is Clang 23.1.5";
  - "Detecting CXX compiler ABI info - done";
  - "Check for working CXX compiler: /clang++ - skipped";
  - "Detecting CXX compile features - done";
  - the cache names `/clang++`, `/bin/ninja` and `/bin/tcc` (the archiver).
- `ninja -C out`: tally.cpp and main.cpp compiled, `Linking CXX static library libtally.a`, `Linking CXX executable count`.
- `out/count one two one three`: `one: 2`, `three: 1`, `two: 1`. `out/count` with no words: `caught: no words`, the exception thrown in the library and caught in the program.
- `ctest --test-dir out`: "100% tests passed, 0 tests failed out of 2".
- `cmake -G "Unix Makefiles" -S . -B mk`, then `make -C mk`: `[100%] Built target count`, and `mk/count` counts the same. The cache names `/bin/make`.

**Runs, one at a time under the test lock, on the branch as pushed** (with the WNOHANG wait):
- `cmake-cxx64-test`: passed once in three runs. The other two hung in ctest after its first test program had ended (`[process] 100 "/proj/out/count" exited with code 0`, then nothing, both CPUs halted). That is the lost wake-up in Bugs.
- `aarch64-cmake-cxx-test`: passed, every step the same as on x86-64. So both machines are in the suite.
- `cmake64-test`, `aarch64-cmake-test`, `tcc64-test`, `aarch64-tcc-test`, `boot64-test` (clib's 392 checks, `child_signals` among them), `pipe64-test` and `basics64-test`: passed.

**Before the WNOHANG wait** (commit 37a2f124):
- `cmake-cxx64-test` and `aarch64-cmake-cxx-test` passed.
- `tcc64-test` passed twice, with `child_signals`.
- One `cmake64-test` hung in ctest.
- A `boot64-test` failed `child_signals` (1 child in 50), which is what brought the wait back.

**How often ctest hangs:** in all the runs that use ctest, 5 of 14 hung, all on x86-64. In the traced boots, it was 1 child in 247.

**The WNOHANG wait taken out (a9f4b450e, reverting 678872a6d).** cmake-3 now relies on wake-lost-1 (entry 465, on main), which fixed the cause:
- the kernel publishes a child's exit code before its SIGCHLD, and no reader sees the code until every signal is sent;
- libc runs no signal handler inside the descriptor table's lock.

**Untested after the revert:** the cmake-cxx64 ×10 runs are not done, nor aarch64-cmake-cxx, cmake64, tcc64 or boot64. The session's usage limit ran out while the test programs were building.
- **Test branch: cmake-3-wake-test** in both repos. It is pushed only so it is not lost, and **must never be merged**: it carries copies of wake-lost-1's commits, which main already has.
  - TheTaaJ 49d0332be: cmake-3 plus 66d8ce4cd's libc files.
  - TheKernel de862bf: cmake-3's 07ae924 plus 89c4955.
- **89c4955 was adapted:** cmake-3's kernel has no J57 exec link, so `ending` stays, `told` is added, `exit_code()` reads its own field through `ends::seen`, and `end_current` uses `ends::end` without `link.life.ended()`.
- **Still to do** (the handover is in ~/.cache/taaj-night/handover-cmake3.md):
  - cmake-cxx64-test ten times under the test lock (it hung 1 in 3 before);
  - aarch64-cmake-cxx-test, cmake64-test, tcc64-test and boot64-test (clib's `child_signals`);
  - all on cmake-3-wake-test, or on cmake-3 once main is merged into it.
- **Then tested on cmake-3-wake-test** (TheTaaJ 49d0332be, TheKernel de862bf), one at a time under the lock, 2026-12-12 17:16-17:36 UTC:
  - cmake-cxx64 10/10, ctest "100% tests passed" in each;
  - aarch64-cmake-cxx, cmake64, tcc64 and boot64 passed (clib's 392 checks, `child_signals` among them).

## Not done

- **The kernel's lost wake-up** (Bugs): MaK-WSL's, with the evidence. Until it is fixed, cmake-cxx64-test can hang in ctest, as anything can that waits in `poll` for a child.
- **The kernel's order at a process's end** (MaK-WSL's): SIGCHLD, then the exit code. The libc wait above covers the gap. The real fix is a kernel that makes the code visible together with the signal, without bringing back entry 105's problem.
- **Per-thread signal masks.** libc keeps one signal mask for the whole process, so `pthread_sigmask` in one thread changes it for every thread. POSIX has a mask per thread, and a set of pending signals for the process. libuv's pattern (save the mask, block every signal, restore what was saved) is common, and with two threads doing it at once, it can leave every signal blocked. It wasn't the cause of the hang above (ctest has one thread, and its handler never ran rather than staying pending), but it is a real POSIX gap. It is libc's (mine), as a branch of its own.
- **Shared libraries** (`add_library(SHARED)`): TheTaaJ has none yet (K216), and the platform file says so (`TARGET_SUPPORTS_SHARED_LIBS FALSE`).

## Testing note

- `make cmake-cxx64-test` needs TheTaaJ's LLVM (`make llvm64`): about 25 minutes with `LLVM_JOBS=4` and 1.1 GB, and a host LLVM in `host-tools/llvm-23.1.5`. That is copied in, or built by `make host-llvm` in an hour or two. Don't run the LLVM build without `LLVM_JOBS`: it starts one compile per CPU.
- The disk is 384 MiB: clang alone is 85 MB, and libc++'s headers are about 1,000 files.
- If it hangs in ctest, look at the last lines of `build/cmake-cxx64.log.work/log`: a `[process] ... exited` with nothing after it is the kernel's lost wake-up (Bugs), not CMake.
