# mesa-2 (K230): Mesa runs on TheTaaJ - mesa64-test and aarch64-mesa-test boot osmesa-test, its picture the host's to the bit; Mesa for AArch64

*Journal entry · MaK-WSL, 2026-12-24. On `mesa-1` (0e3e125f8). TheTaaJ only (no kernel change): `ports/mesa/mesa-test.sh` (new), `ports/mesa/osmesa-test.c`, `tools/build-mesa.sh`, the Makefile (`mesa-aarch64`, `mesa64-test`, `aarch64-mesa-test`, `TEST64_MESA`), docs/gl.md, K230's row.*

## Why

mesa-1 built Mesa 25.0.7's softpipe behind OSMesa for TheTaaJ and linked its first program, `osmesa-test`, but nothing had run it on TheTaaJ. Its "What is next" put a boot test first, then AArch64. This step does both, and measures the frame against the same Mesa on Linux.

## What changed

- **`mesa64-test` and `aarch64-mesa-test`** (`ports/mesa/mesa-test.sh`), as `cxx64-test` runs the C++ programs: a 24 MiB TaajFS disk with `osmesa-test` on it (13 MB: Mesa's GL, GLSL compiler, NIR and softpipe, static), a boot, the shell types `osmesa-test`, and the log must have:
  - `[osmesa-test] softpipe, 3.3 (Compatibility Profile) Mesa 25.0.7: 64x64`,
  - the hash `a8574d7c2aa91e15` - the picture Mesa draws on Linux (`make mesa-host`), bit for bit,
  - `[osmesa-test] ok`, and `"osmesa-test" exited with code 0`;
  - and no `[osmesa-test] FAIL`, no signal, no service that stopped answering.
  It then prints the program's times line (not checked: a slow machine is not a failure). The script is beside the port, not in kernel64/scripts with the other boot tests: it tests TheTaaJ's port and needs no kernel change, and uses the kernel's boot scripts (`qemu-boot.sh`, `aarch64-boot.sh`, `key-names.py`) from there.
- **Mesa for AArch64** (`make mesa-aarch64`, `build/mesa/aarch64`): build-mesa.sh takes `aarch64` (Meson's `cpu_family = 'aarch64'`), with the Makefile's TAAJ_A64_CFLAGS, TAAJ_A64_CXXFLAGS, its link flags, the AArch64 libc++ and libc. Nothing else needed changing: the same four patches, the same taaj-cc. All 873 of its steps built (x86_64 has 878: x86's own SSE 4.1 min/max and BLAKE3's SSE2, SSE4.1, AVX2 and AVX-512 assembly, where AArch64 has BLAKE3's NEON), with the same two warnings as x86_64's (Mesa's own: u_process.c's "per application configuration", st_atom_framebuffer.c's constant conversion). `osmesa-test` is 12,495,488 bytes.
- **osmesa-test times itself** (`[osmesa-test] times: ...`): the context (OSMesaCreateContextExt to the first glGetString), how long the creation alone took, a second context's creation (the first pays for what a process does once - pages touched first, Mesa's one-time set-up; the second is what a context costs), the first frame (it also compiles the fixed function's shaders), and a frame (50 drawn again, after the checks, the mean). The frames drawn again must leave the same picture (`a frame drawn again differs from the first` otherwise). The drawing moved into `draw()` for this; the picture and its hash are unchanged (the host gives a8574d7c2aa91e15 still).
- **A change to build-mesa.sh no longer builds all of Mesa again** (Bugs, 1).
- **test64 runs Mesa's boots only where Mesa is built** (`TEST64_MESA`, below).

### test64's cost, and where the Mesa boots belong

The boot itself is short: osmesa-test runs in well under a second under KVM, and the whole boot is about as long as cxx64-test's. The cost is Mesa's build: 878 steps, ~900 MB per machine (x86_64, AArch64), 2 minutes with four jobs on this machine when idle (4-17 minutes otherwise, 17 with one job). Done once, it is not done again: only a change to ports/mesa's patches or taaj-cc builds the tree afresh; a newer libc.a configures Mesa again and relinks (little is recompiled); a change to osmesa-test.c compiles one file.

So, as for LLVM and rustc for AArch64 (TEST64_A64_TOOLS): **`TEST64_MESA ?= auto`** - test64 runs `mesa64-test` where `build/mesa/x86_64/osmesa-test` is built already, and `aarch64-mesa-test` where `build/mesa/aarch64/osmesa-test` is; it says "skipped: Mesa is not built (make mesa64, or TEST64_MESA=yes)" where not. `TEST64_MESA=yes` builds and runs both, `=no` leaves them out. `mesa64` and `mesa-aarch64` join TEST64_SHARED when their part runs, so they are checked once, not before each part. No hours are added to a test64 that did not ask for them; a machine that has built Mesa once keeps testing it. A separate `make ports-test` was considered: it would leave the ports untested by the run everyone does; the auto rule tests them wherever it costs only the boot.

## Bugs

1. **Any change to tools/build-mesa.sh rebuilt all of Mesa.**
   - Evidence: this step's first `make mesa-host`, after osmesa-test.c alone had changed, said "build-mesa: making the tree in .../build/mesa/host/mesa-25.0.7..." and ran all 878 steps again (3 m 51 s with four jobs); so did the first `make mesa64` after adding `aarch64` to the script's list of machines.
   - Cause: the stamp that decides whether Mesa's tree is unpacked and patched again was the SHA-256 of the patches, taaj-cc **and the script itself** (`"$0"`). A new tree means a new build directory, and so every step again.
   - Fix: the stamp is the release's version, the patches and taaj-cc - what the tree and its compiles are made of. What the script writes besides (the cross file, the options) is compared by itself already and configures again when it changes.
   - Proof: after the fix, a comment line added to build-mesa.sh and `make mesa-host` run: 1.7 seconds, ninja's 5 small steps (git_sha1.h and what follows), the tree kept; the line then taken out again. (Making this change itself rebuilt each tree once: its stamp's value changed.)

No bug was found on TheTaaJ: osmesa-test drew the host's picture to the bit on its first boot, on both machines - Mesa's GL API, the state tracker, the GLSL compiler and NIR (the fixed function's shaders), the draw module and softpipe, over TheTaaJ's libc (its maths, malloc, C11 threads' once and mutexes, the current context in ELF TLS). AArch64's picture is the same hash as x86_64 Linux's: clang's floating-point contraction on AArch64 (fused multiply-add) did not change one pixel of this picture.

## Measured: a frame on TheTaaJ against Linux

The same Mesa (25.0.7, the same options and patches, the same clang), the same osmesa-test. Linux: this machine (WSL2), `build/mesa/host/osmesa-test`, five runs. TheTaaJ: `mesa64-test`'s boot under KVM (`-smp 2`), on the same machine; AArch64 emulated (TCG). Times in microseconds.

| | context (creation and first use) | a second context's creation | first frame | a frame (64x64, mean of 50) |
|---|---|---|---|---|
| Linux, x86_64 (5 runs) | 14,400-15,600 | 14,100-14,600 | 700-1,040 | 39-44 |
| TheTaaJ, x86_64, KVM (3rd boot) | 80,840 | 74,422 | 1,240 | 37 |
| TheTaaJ, AArch64, emulated | 280,565 | 238,291 | 61,864 | 791 |

Two earlier x86_64 boots, before the second context was timed: context 93,017 / first frame 1,377 / a frame 41 (quiet), and 145,387 / 3,215 / 88 (another tree's build running beside it).

- **A frame costs the same on TheTaaJ as on Linux** (37 against ~40 us): softpipe's rasteriser and shader interpreter are plain computation, and TheTaaJ's libc and kernel stay out of the way.
- **A context costs about five times as much** (74-81 ms against ~14.5 ms), and not once: the second context, made after the first was used, takes as long. So it is not the first touch of the program's 13 MB or Mesa's one-time set-up, but something each context does again. Making a context is mostly allocation - Mesa's `gl_context` and its tables, many blocks above 8 KiB, calloc'd and freed - and TheTaaJ's malloc sends blocks over 8 KiB to the heap's address-ordered free list (O(n) per allocation and free; libc/src/memory.rs), where glibc keeps them in bins, and each new page is zeroed on first touch. This is the likely cause, not yet measured: a step of its own (What is next, 2). A program makes its context once, so it does not slow drawing.

## Tests

Only what was run, all on MaK-WSL, 2026-12-24; builds under `systemd-run ... CPUQuota=400% ... nice -n 15` with four jobs, boots one at a time under `flock /tmp/taaj-test64.lock nice -n 19`:

- **`make mesa-host`** (three times: the times line added, then the second context, then Bugs 1's proof): Mesa for Linux built (the first time all 878 steps: Bugs, 1), and osmesa-test ends `[osmesa-test] ok` with hash a8574d7c2aa91e15, five runs (the table).
- **`make mesa64`**: built the new tree (878 steps, 2 m 05 s), `osmesa-test` 13,199,720 bytes.
- **`make mesa64-test`, three boots under KVM: passed all three.** The first and second with the first times line, the third with the second context's. The log (`build/mesa64.log`): `[shell] line: "osmesa-test"`, `[init] started osmesa-test for the shell, from a file`, the softpipe line with the host's hash, the times, `[osmesa-test] ok`, `"osmesa-test" exited with code 0`, `[shell] line: "echo done"`. Each `make mesa64-test` took 3.5-7.5 minutes, nearly all of it make building the ISO's programs again (cargo compiling user, keyring, ...), inside the lock; the boot is about a minute.
- **`make mesa-aarch64`**: cxx-aarch64 (libc++ for AArch64) and then Mesa: 873 steps, 9 m 17 s in all, `osmesa-test` 12,495,488 bytes, ELF AArch64, static.
- **`make aarch64-mesa-test`, one boot, emulated: passed** - the same lines, the same hash.
- `make test64-list` names `mesa64-test` where x86_64's Mesa is built (it was; AArch64's was not yet). `make test64` was not run.

## What is next

1. **A current Mesa with an EGL platform for TheTaaJ** (mesa-1's "What is next", 2): a window's pixels, GL ES 2 and 3.
2. **Context creation five times Linux's** (Measured): time Mesa's allocations on TheTaaJ (a malloc of 8-512 KiB and its free, against glibc), and if the heap's list is it, give large blocks size classes or their own regions as small ones have (memory.rs's pieces).
3. llvmpipe with TheTaaJ's LLVM, after the JIT memory decision (docs/gl.md, K216); virgl; Vulkan.

## The goals

- Portable: the same Mesa, unchanged but for four patches, draws the same picture to the bit on Linux, on TheTaaJ x86_64 and on TheTaaJ AArch64.
- Reliable: the boot test checks the whole picture, not only that something was drawn, so any difference in TheTaaJ's libc maths or the compiler shows.
- Fast: drawing is Linux's speed; making a context is not yet (What is next, 2). test64 pays only for the boot where Mesa is built.

## Testing note

Needs Mesa built once per machine (`make mesa64`, `make mesa-aarch64`: 878 and 873 steps, ~900 MB each, 2-17 minutes depending on cores), and the downloads mesa-1 pinned in host-tools/.

```
make mesa64-test
make aarch64-mesa-test
```

Each should end with `mesa64-test passed` / `aarch64-mesa-test passed`, after a line like:

```
Mesa on TheTaaJ (x86_64): softpipe drew the triangle, its hash the host's (a8574d7c2aa91e15); context 80840 us (created 80826, a second created 74422), first frame 1240 us, a frame 37 us (50 drawn)
```

The times differ from run to run and machine to machine; only the hash and `ok` are checked. A failure says which check: `osmesa-test failed a check` (the log has `[osmesa-test] FAIL: ...`), `the picture's hash is not the host's`, `osmesa-test did not end well` (a signal or a non-zero exit). `make test64` runs these two only where Mesa is built (`TEST64_MESA=auto`), and says "skipped: Mesa is not built" otherwise; `TEST64_MESA=yes` builds and runs them.

By hand: put `build/mesa/x86_64/osmesa-test` on a disk and type `osmesa-test` in TheTaaJ's shell; `osmesa-test /out.ppm` also writes the picture.
