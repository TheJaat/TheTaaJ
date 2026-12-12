# Ninja on TheTaaJ (ninja-1)

*Journal entry #NNN · ninja-1, written on TheJat-WSL, 2026-12-09, the night the user asked for every item's next real step. K263's first step, in the `ci` lane. Repos: TheTaaJ and TheKernel (the boot test and basics.c).*

## Why

Most C and C++ projects today build with CMake, and CMake writes its builds for Ninja (LLVM's among them). K263 asks for both. Ninja is the smaller and comes first: CMake without Ninja could only write Makefiles, and a build TheTaaJ can run needs something to run it.

## What it is

- **Ninja 1.12.1**, upstream's C++ as it is, in `ports/ninja`: the files ninja is made of on a POSIX system, unchanged, with `UPSTREAM` saying where they came from (the archive's SHA-256) and what was left out (Windows, the tests, the browse tool). 540 KB, so it is kept in the repository, as pdpmake and NASM are.
- **Built** by the Makefile with the C++ port (entry 072): `make ninja64`, `make ninja-aarch64`. This is the flag list upstream's `configure.py` gives a POSIX system with `ppoll` (`-DUSE_PPOLL`). The program is about 1 MB on each CPU.
- **It runs** commands as on Linux:
  - each through `/bin/sh -c` with `posix_spawn`, its output on a pipe;
  - waiting for the output with `ppoll`, with SIGINT, SIGTERM and SIGHUP blocked except inside the wait.

  Nothing of ninja had to change for TheTaaJ.
- **The C library** gained what ninja needed and did not find:

| Function | What it is |
|---|---|
| `getopt_long`, `getopt_long_only` (new `getopt.h`) | long options: a whole name or a prefix only one has; `=value` or the next word; optional arguments; a flag set instead of a return value. Like the library's `getopt`, it never reorders: options end at the first word that is not one |
| `ppoll` (`poll.h`), `pselect` (`sys/select.h`) | `poll` and `select` with a signal mask for the wait, and a `timespec` |
| `getloadavg` (`stdlib.h`) | the three load averages from `/proc/loadavg`, or -1 where there is none (TheTaaJ's `/proc` has none yet: ninja's `-l` then never holds back) |

- **sigsuspend**, fixed (Bugs, 1).

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where Ninja's source lives | In the repository, unchanged (`ports/ninja`), with where it came from | Downloaded at build time, as git's (K260): git's release is 62 MB unpacked. Ninja's needed files are 540 KB, and a build that needs no network is the house rule where it can be had |
| How it is built | The Makefile's own rule, upstream's file list | Upstream's `configure.py` (it would need Python on the build host to write a `build.ninja`, and a host ninja to run it); its CMakeLists (a host CMake) |
| Waiting for commands | `ppoll`, added to the C library | `pselect` alone (also added): upstream prefers `ppoll` where there is one, and it has no `FD_SETSIZE` limit |
| The mask's race in `ppoll` | The library counts the handlers it runs. If setting the wait's mask let a pending signal's handler run, `ppoll` returns EINTR without waiting | Setting the mask, then waiting: a pending Ctrl+C would run its handler before the wait, and the wait would go on until the next command ended |
| `getopt_long` reordering | None, as the library's `getopt` | GNU's reordering of arguments (`ninja target -v`): a library that never reorders is POSIX's, and ninja's own usage puts options first |
| Ninja's own tests (gtest) | Not run on TheTaaJ (Not done) | Porting gtest first: the boot test checks what a build system must do instead, end to end |

## Bugs

1. **`sigsuspend` with a pending signal waited for another one.** Evidence: reading `signal.c` while writing `ppoll`. `sigsuspend` set the mask, and the signal its mask let in ran its handler then, inside `sigprocmask`. It then called `pause()`, which waited for the next signal, for ever if none came. POSIX says the handler that runs is the one waited for. Fix: the library counts the handlers it runs (`handled`), and `sigsuspend` does not wait if one ran as the mask was set. `ppoll` and `pselect` use the same count. Proof: basics.c's new check, "sigsuspend runs a pending signal it lets in, and returns", "at once". Without the fix it waits until the test's time is up.
2. **`getopt_long_only` took `-h` as a long option when `h` was a letter of optstring.** glibc's rule is that a single letter optstring has stays a letter. Found by reading glibc's documented rule before the test, and fixed. Proof: unix_test.c's case `{"-h", "-he", "-x"}`, the same as the host's.

3. **My test's mistakes, both found by its first runs:** `ninja64-test` did not depend on `cprogs64`, so on a fresh tree there was no `sh` to put at `/bin/sh`. And `ninja -t commands` and `ninja -t clean`, typed without `with files`, were refused `build.ninja`: a program the shell starts with no `with` is given no files. Both are fixed.

## How I checked it

- **`make libc-test`:** `unix: 326 checks, all the same as the host's or as POSIX says`.
  - 17 new `getopt_long` and `getopt_long_only` cases, each compared with the host's (glibc's, told not to reorder by `+`):
    - whole names and prefixes, an ambiguous prefix;
    - `--name=value` and `--name value`, a missing argument, quietly (`:`) and not;
    - an optional argument, a flag;
    - an unknown name, an argument given to one that takes none;
    - `--` ending them, a word that is not an option ending them;
    - `-name` and letters in `getopt_long_only`.
  - `getloadavg` against the host's, and with 1 and 0 asked.
- **`ninja64-test` and `aarch64-ninja-test`** (new, `kernel64/scripts/ninja-test.sh`). In `/proj` on TheTaaJ, a `build.ninja` with tcc. Each step is checked in the log:
  - `ninja --version`;
  - the first build (three steps, `prog: 42`), then "no work to do";
  - after `util.c` changed, only `util.o` and the link; after `util.h` changed, both and the link;
  - `-t commands`;
  - `-n`, which says without starting tcc; then the real build does what it said;
  - a compile error: `FAILED: bad.o`, tcc's message, "build stopped", exit 1;
  - `-t clean` (3 files);
  - `with files ninja`, refused the right to start programs, says so and starts nothing;
  - everything built again.

  Ninja's `.ninja_log` is read off the disk. `main.o`, `util.o` and `prog` are byte for byte what the host's cross tcc makes from the sources as they ended up.
- **`basics64-test`** and **`aarch64-basics-test`**: basics.c checks `sigsuspend` with a pending signal, and `ppoll` and `pselect` on TheTaaJ:
  - a pending signal let in: EINTR at once;
  - a signal while waiting: EINTR after the alarm's second;
  - a timeout: 0;
  - `pselect` saying what is ready;
  - the mask as it was after them all.

## Not done

- **CMake.** It needs `fork` twice over: libuv's `uv_spawn` (which CMake runs its commands with: `execute_process`, `try_compile`) and kwsys's `ProcessUNIX.c` both fork and exec, and TheTaaJ has no fork. The next step is a patch to each that uses `posix_spawn` with file actions, as git-1 did for git's `run-command.c`. libuv also needs a poll backend (its `posix-poll.c` is there for this). Then CMake's bootstrap cross-built, with the host's CMake for the first stage.
- **Ninja's own tests** (`ninja_test`, gtest) on TheTaaJ.
- **`/proc/loadavg`**, for `getloadavg` and `ninja -l` (K227's `/proc`).
- **Reordering in `getopt_long`** (`ninja prog -v`): not done on purpose. If a port needs it, an `optstring` with `-` or GNU's default could ask for it.

## Testing note

- `make libc-test`: "unix: 326 checks, all the same as the host's or as POSIX says".
- `make ninja64-test`: "ninja64-test passed". `make aarch64-ninja-test`: "aarch64-ninja-test passed".
- `make basics64-test`, `make aarch64-basics-test`: "basics: N checks, all passed".
