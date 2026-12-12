# A program's start taken apart, and big tools' load timed (spawn-1, K212 step 1, K265)

*Journal entry #374 · MaK-WSL/sched, 2026-12-09, the user's day of development ("we have to do entire development today only"): K212's first step, measuring each step of one spawn, and K265's measurement. Measured only: nothing in libc's `spawn.rs`, init or the kernel changed - those are TheJat-WSL's lanes, and steps 2-4 of K212 will be told to TheJat-WSL first.*

## Why

`schedbench`'s spawn (start a program that exits at once, and wait for it) took 3.5-5.2 ms on MaK-WSL under KVM, where Linux 6.6 takes 0.36-0.49 ms for the same program on the same PC (K212's row). Before making it faster, each step's share has to be known: K212's steps 2-4 (fewer round trips, a prepared image per program, memory on first touch) each go after a different part, and the order should follow the numbers.

K265: `ld.lld --version` took 7.6 s on AArch64 and clang 13 s (entry 76's notes), nearly all of it loading. Where that goes on the PC, under KVM, was not measured.

## What was done

### `schedbench`: the spawn steps (`kernel/kernel64/scripts/schedbench.c`)

A start through `posix_spawnp`, as TheTaaJ's libc does it (`libc/src/spawn.rs`): each PATH directory asked for the file until one has it; its size; a memory object made, the file read into it (`READ_INTO`, one request to the file service), sealed; the request to init, which asks the kernel (`spawn_image`: the ELF checked, the page tables made, the writable parts copied) and answers with the process. Then the child's libc starts, its `main` runs and returns, and the parent's `waitpid` sees it.

A C program cannot see inside libc or init without changing them, which this step does not do. So `spawn steps` times, 20 times, medians:

| Step | How it is timed |
|---|---|
| find | the same PATH search, by `stat` (libc's order: `PATH`, or the root then `/bin`) |
| read | the found file `open`ed, `mmap`ed and every page touched, then unmapped |
| call | `posix_spawnp` as a whole |
| init and kernel, at least | the call less find and read |
| call to waitpid | `posix_spawnp`'s return to `waitpid`'s |
| with a pipe: to the child's main | a second start, its stdout a pipe (`posix_spawn_file_actions_adddup2`): the child (`schedbench stamp`) writes `now_ns()` first thing in `main`; CLOCK_MONOTONIC is one clock for every program |
| with a pipe: exit to waitpid | the child's second time, just before `main` returns, to `waitpid`'s return |

The test (`schedbench-test.sh`) needs the line and puts a row in its table; it fails if a step could not be measured.

### `schedbench load PATH ARGS...` (K265, by hand)

A big program's file read two ways - `read()` into a buffer, and mapped with every page touched - then started with ARGS by `posix_spawn` and waited for. Run on a disk with clang and ld.lld (the ones `clang64-test` puts on its disk) by a boot script kept out of the repository: not a test, a measurement.

## The numbers

`make schedbench64-test` on MaK-WSL under KVM (TheTaaJ-sched, 2026-12-09, the last of four runs; medians of 20, in microseconds; `schedbench` is a 251 KiB file):

| Step | 1 CPU | 2 CPUs | 4 CPUs |
|---|---|---|---|
| `spawn` (start and wait, as before) | 2382 | 2656 | 2865 |
| find (PATH search by `stat`) | 116 | 126 | 143 |
| read (mapped, every page touched) | 513 | 520 | 594 |
| the call, `posix_spawnp` | 1584 | 2820 | 1899 |
| **init and kernel, at least** (call - find - read) | **885** | **2162** | **1145** |
| the call's return to `waitpid`'s | 705 | 7 | 1328 |
| with a pipe: the call | 1529 | 4580 | 1226 |
| with a pipe: the call's start to the child's `main` | 1526 | 1198 | 1225 |
| with a pipe: `main`'s return to `waitpid`'s | 680 | 2982 | 1118 |

Each line is its own median, so they do not add up exactly. The runs were made from one tree that also held `sched-8`'s K252 measurement (`wake split`, the last thing `schedbench all` does); it is not on this branch, and the steps above ran before it. Earlier runs the same day, with other sessions' boots on the host, gave the same shape (spawn 2.3-3.1 ms when the host was quiet; up to 45 ms at 4 CPUs when it was not - that run is left out).

K265, `schedbench load` by hand (a boot with 2 CPUs and one with 1, under KVM; the two runs of each program are one after the other, so the second finds the file in the page cache):

| Program | Size | `read()` all of it | mapped, every page touched | `posix_spawn` returned | `--version` done |
|---|---|---|---|---|---|
| clang, 2 CPUs | 80591 KiB | 1098, 1214 ms | 1076, 1178 ms | 87, 105 ms | 93, 109 ms |
| ld.lld, 2 CPUs | 45343 KiB | 645, 665 ms | 648, 664 ms | 57, 58 ms | 59, 60 ms |
| clang, 1 CPU | 80591 KiB | 796, 810 ms | 758, 749 ms | 83, 84 ms | 83, 84 ms |
| ld.lld, 1 CPU | 45343 KiB | 464, 582 ms | 443, 432 ms | 44, 50 ms | 44, 50 ms |

**Cold** (a third boot, 2 CPUs; the first thing run after the shell came up, so nothing of either file was cached): the shell's `time with readonly /clang --version` took **0.16 s** (the 2 CPUs busy for 0.10 s), `/ld.lld --version` **0.06 s**. The `load` lines after it matched the warm ones above (clang started in 90 ms, ld.lld in 50-52).

## What the numbers say

- **Starting a program here is mostly init and the kernel, then the child's own start.** Of the ~1.6-2.8 ms call, finding the file is ~0.1 ms and reading it at most ~0.5 ms: init's work and `spawn_image` are at least 0.9-2.2 ms. That is where K212's step 2 (fewer round trips, the child's setup in the start request) and step 3 (a prepared image cloned per start, no ELF check or copying each time) aim.
- **The child is not at `main` when the call returns.** From the call's start to `main` is ~1.2-1.5 ms, about the call's own time: the child's libc start-up runs while the parent is still being answered - on 2 CPUs the child had often ended before the parent's `posix_spawnp` returned (7 us from there to `waitpid`).
- **Ending costs as much as starting:** `main`'s return to the parent's `waitpid` is 0.7-3 ms - the child's descriptors closed (each a message to a service), the process torn down, and the parent woken. K212's step 4 (an ended process freed after `waitpid`, not before) is for this part.
- **A pipe for stdout costs:** the same start with one `adddup2` took 1.5-4.6 ms to call - passing a descriptor to the child is more messages.
- **K265: the loading is not where big tools lose time on the PC.** `posix_spawn` of the 80 MB clang returns in 83-105 ms and `clang --version` is done in 84-109 ms - from the page cache. Reading the same file through `read()` or a mapping, a page or a message at a time, takes 0.75-1.2 s: ~70-100 MB/s, against READ_INTO's ~900 MB/s. So the AArch64 figures (7.6 s, 13 s) are AArch64's emulation and its disk; on the PC, under KVM, a big compiler already starts in about 0.1 s once its file is cached. Cold, from the disk, clang takes 0.16 s.

## Bugs

1. **The first run found no `schedbench` on PATH** (`schedbench64-test`, 1 CPU: `schedbench: spawn steps: schedbench not found on PATH`, then the test's "no spawn steps" FAIL).
   - **Cause:** my search treated an empty PATH as `/bin` only. On TheTaaJ the shell starts programs with no PATH, and libc then looks in the root first, then `/bin` (`search_path()` in `spawn.rs`); the test puts `schedbench` in the root.
   - **Fix:** `find_on_path` copies libc's default, `/:/bin`, and does not double a directory's `/`.
   - **Proof:** the next run printed the steps at 1, 2 and 4 CPUs and passed.
2. **A `read()` of the file is not READ_INTO, and over-counted the read twice over** (my measurement's own bug).
   - **Evidence:** the third run read the 251 KiB file with `read()` into a buffer: 2.9-4.4 ms, more than the whole `posix_spawnp` call (1.3-2.6 ms), which reads the same file; "init and kernel" came out at -1.5 to -2.5 ms.
   - **Cause:** libc's `read()` goes to the file service in many small requests; `posix_spawn`'s `READ_INTO` is one, the file service writing into the memory object.
   - **Fix:** the steps read by mapping, which asks a page at a time but from the page cache shared with programs (entry 322): 0.6 ms. That still over-counts, so the remainder is printed as "at least". `load` keeps both ways and prints them, for K265.
   - **Proof:** the last run's "init and kernel" is positive at every CPU count (table above).
3. **The stamp child wrote through stdio**, so its buffer was flushed at exit and counted in "exit to waitpid". Fixed before the numbers above: it writes with `write()`, its first time before its second is taken.
4. **A slip while editing, caught before any commit:** a scripted edit cut `schedbench.c`'s middle (the wake, scale, fair and nice sections) when it replaced the `load` function. The C compiler caught it (an undeclared `sleeper_n`); the sections were put back from git and the diff checked to add only (one line changed: the usage text).

The run with the 4-CPU numbers disturbed (spawn 45 ms, hand-off 64 us) was another session's boots on the same host at once; it was run again and is not in the table.

## The microkernel's goals

The user's condition for K212: never at the cost of the microkernel's goals (who-does-what.md, Goals).

| Goal | Kept? How |
|---|---|
| The kernel stays pure: no files, paths or page cache in it | Kept: no kernel change. The measurement is a C program |
| init decides every start | Kept: unchanged; every start measured went through init |
| Every start checked, own random addresses (ASLR) | Kept: unchanged |
| A sandboxed program gets no more than it was handed | Kept: `schedbench` runs `with programs` as before; the pipe is its own |
| No global lock on the spawn path | Kept: nothing added to it |
| Lanes: libc's spawn, init, memory objects are TheJat-WSL's | Kept: not edited; what cannot be seen from outside is said so above |

## Not done

- **Inside the call:** the size request, `memory_create`, the seal, init's own work and the kernel's `spawn_image` cannot be told apart from outside. Each needs a time taken inside libc's `spawn.rs`, init or the kernel - TheJat-WSL's files, so it is K212 step 2's first part, told to TheJat-WSL first. The tracer (`trace`) records system calls and messages with times, but a start's events from three processes would still have to be matched up by hand; worth a tool of its own with step 2.
- **READ_INTO's own time** is not measured: no C call reaches it.
- **AArch64 and TCG** numbers: KVM only here.

## Also on this branch: the user's decisions of 2026-12-09 (~16:25 UTC)

Written where the work list keeps them (`who-does-what.md`'s "Waiting for you", the items' Notes, `lanes.md`):

- **U9 answered:** K216, shared libraries, and J90, the shared libc, are MaK-WSL's (`sched` lane), designed with K212's prepared images (step 3). J90's row is still in the `libc` lane's table, which is not this session's to edit (rule 6): TheJat-WSL is asked in the mailbox (MaK-WSL 4) to take it out, and `sched` takes it in then. lanes-check passes meanwhile.
- **U10 answered:** no Linux compatibility layer for now; K276 stays listed, in no lane.
- **J123 decided:** only `local` and `set -o pipefail`; `sh` stays POSIX otherwise.
- The old `shell-4` branch was deleted on GitHub; `shell-4b` holds all of it (`who-does-what.md` did not name `shell-4`, so nothing there changed).

## Testing note

- `make schedbench64-test` (1, 2 and 4 CPUs): `schedbench: spawn steps: find N us, read N us, call N us (init and kernel at least N us), call to waitpid N us; with a pipe: call N us, to the child's main N us, exit to waitpid N us (medians of 20; the file N KiB)`, and a table row "... find/read/init and kernel/to waitpid - piped: to main/exit to waitpid".
- By hand, on TheTaaJ: `with programs schedbench load /clang --version` - the file's size, `read()` and mapped times, and how long the start and the run took.
