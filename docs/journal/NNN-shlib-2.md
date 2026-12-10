# Linking ahead of time: imaged links a program with its libraries from /system/lib into one static image; every program says its float ABI, and imaged refuses the other kind (shlib-2, K216 with hardfloat-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-10. On `imaged-1`. **Merge order assumed:** `spawn-3`, `shlib-1`, `imaged-1`, then this; `hardfloat-1` (Track F) before or after - either works (below).*

## Why

Track F's `hardfloat-1` moves every user program and libc to hard float: SSE2 on x86_64, FP/SIMD on AArch64. That changes libc's float ABI: a `double` is passed in an XMM or V register, not in a general one. ELF has no field for this. A program built soft float and a library built hard float link without a word, and then each reads garbage where the other put a float.

The coordinator asked for two things before shlib-2 links anything:
- every shared object built with the same targets and libc;
- a guard that a loader can check, refusing a mismatch with a clear reason.

## What was done, part 1: the float ABI guard

- **The note** (`libc/src/imaged.rs`, `ABI_NOTE`):
  - an ELF note, name "TheTaaJ", type 1, holding 4 bytes;
  - bit 0 is set for hard float;
  - it sits in the same module and object as libc's `_start` (one codegen unit, LTO), so every program linked with libc carries it.
  - Its value comes from the target's own features (`sse2` on x86_64, `neon` on AArch64), so it is right on whichever target builds it. That is why the merge order with `hardfloat-1` does not matter: before it, programs say soft; after it, hard; and imaged, built by the same Makefile, says the same.
- **The linker scripts** (`user/user.ld`, `user/cxx.ld`): `.note.taaj` is kept (KEEP, before the `/DISCARD/` that drops every other note) in a PT_NOTE of its own, the last program header, so none before it moves (`tools/build-llvm.py` finds PT_GNU_STACK by type anyway). The kernel's loader skips headers it does not use.
- **The reader** (`hard_float`, host-tested): it reads the PT_NOTE segments, note by note, and refuses a note that runs past its segment.
- **imaged's guard** (`plan.rs`, `float_abi_refusal`): before a program would be linked with libraries (a non-empty PT_DYNAMIC, or ET_DYN), imaged compares its note with its own build. The libraries are built as imaged is: the same targets, the same libc.a.
  - The other kind is refused: "it was built soft float, and this system's shared libraries are hard float", or the reverse.
  - No note is refused: "it has no note of its float ABI (built before TheTaaJ wrote one, or without libc)".
  - The same kind is refused, for now, only as "linking ahead of time is not built yet".
  - A trivial image (imaged-1) links nothing, so it is not asked.

## What was done, part 2: linking ahead of time (the coordinator: "needed libraries, relocations, libc.so")

- **`user/src/bin/imaged/link.rs`**: the linker. It is pure (no system calls) and tested on the host. What it does:
  - reads the program and the libraries it needs (DT_NEEDED): breadth first, each once, at most 64 in all;
  - places each library after the last, 64 KiB apart (AArch64's largest page, K205), keeping its address within a page;
  - resolves every relocation in the ELF order: the program, then the libraries in the order found. A symbol local to its object is its own;
  - turns everything into what the kernel's loader already takes (kernel64/src/elf.rs): one ET_DYN with only RELATIVE relocations, in a table and a PT_DYNAMIC of its own, in a read-only segment after the rest. So **the kernel does not change**: an image is started, placed at random and relocated exactly as a static PIE is (K25), and every start keeps its own random addresses (K216's rule);
  - for a fixed program (ET_EXEC), writes the values themselves, as the loader would not.
  - **Relocations:**
    - RELATIVE, ABS64/R_X86_64_64, GLOB_DAT and JUMP_SLOT, on both CPUs;
    - TLS: a module id, an offset, or an offset from the thread pointer, written as constants for the one block (x86_64's variant II, AArch64's variant I, as lld writes them in a static program);
    - a weak symbol nobody defines is 0, written in place.
  - **Refused, with the reason:**
    - copy relocations, IFUNCs, TLS descriptors, text relocations, REL or RELR tables;
    - TLS in more than one object;
    - a library's own constructors (only the program's run, from libc's start);
    - a symbol found nowhere ("dynhello needs the symbol lib_add, which none of its libraries has");
    - a library not in /system/lib;
    - a library of the other float ABI.
- **imaged** (`imaged.rs`):
  - `Plan::Link` for every dynamic program of this system's float ABI that is not a trivial image;
  - the libraries are read from `/system/lib`: the signed packages, through "packages", read-only. That is the only other thing imaged holds (`imaged.service`: `grant names send`, `uses packages`);
  - a library is named, never a path: a name with a `/` is refused;
  - the image is sealed and handed back as before. imaged logs what it linked, the image's size, the relocations left for the kernel, and the time it took.
- **libc.so (J90) is not built yet.** TheTaaJ's C code is built `-fno-pic` and its programs at a fixed address, so a shared libc needs a second, position-independent build of libc. That is the next step, with the program's start files. The linker does not wait for it: it takes any library built `-fPIC` and linked `-shared`, and the boot test brings its own.

## The numbers

On the host (`imaged-link-test --ignored --nocapture`), with the host loaded by other tracks' boots (load average 4-7):
- a program calling, through pointers, all 2000 functions of a library that also has 2000 data words and 2000 pointers to them: libc's size in symbols;
- the program is 258712 bytes and the library 673816 bytes; the image is 807616 bytes, with 6000 relocations for the kernel.

| Symbol lookup | Median, ms |
|---|---|
| Every object's symbols searched for each relocation | 47.0 |
| A BTreeMap made once | 3.2 - 4.9 |
| Names left in the file (no copy), and a hash table of its own (FNV-1a, open addressing) | **0.85 - 0.98** |

**Spawn time, static against a prepared image:**
- **In the kernel, the same.** An image is a static PIE: the loader copies its segments and writes its RELATIVE relocations, as for a static program with that many relocations.
- **What a dynamic program adds:** libc's question to imaged, and imaged's linking: under 1 ms on the host for a libc-sized library, measured on TheTaaJ at night (`imaged64-test`'s `timed` part prints libc's `spawn times:` for chello and dynhello, twice each).
- **K212's condition:** all of it is in a user-space service; the kernel gained nothing. The next step for speed is a cache of images keyed by the program's and libraries' contents (§3a): a second start of the same program then costs only the asking.

## The rule for shared objects (docs/shared-libraries.md §5a)

Every shared object TheTaaJ ships is linked with `user.ld`'s rules and the same libc, so it carries the note. When shlib-2 links a program with its libraries, imaged checks each of them as it checks the program: one of the other kind, or with no note, and the program is refused, naming that library.

## Bugs

1. **The test's libraries and programs were not shared or PIE on AArch64.** clang's bare-metal driver (`--target=aarch64-unknown-none-elf`, and x86_64's too) passes neither `-shared` nor `-pie` to the linker: it made an executable named `libtest.so`, and the program's link then said "libtest.so: unknown file type". Fixed: the tests and `imaged-test.sh` compile with clang and link with `ld.lld` directly.
2. **The library could not leave a symbol to the program** (`from_program`): fixed with `-z undefs` for the test libraries, as a shared library may.
3. **Linking a libc-sized library took 47 ms:** every relocation's symbol was looked for through every object's symbols. Fixed with a table made once, then a hash table, and names left where they are in the file: 0.85-0.98 ms (the numbers above).
4. **`imaged-test.sh`'s `chello-pie` had to go.** It was chello with its header changed to ET_DYN: code linked for a fixed address that says it can be moved. imaged-1 refused it, as nothing was linked then. Now imaged would link it, and the kernel would place it at random and it would crash. A forged header hurts only that program, so it is not guarded against. It is replaced by `dynmissing`, a real program needing a library nobody has.
5. **The float-ABI note of the test's objects:** on this branch C code uses SSE (TAAJ_CFLAGS), but libc's Rust half is soft float, and the note says libc's ABI: 0. The compiler's macros would say 1. So `imaged-test.sh` reads chello's note and gives the test's objects the same (`dynlink/note.h`). hardfloat-1 makes the two halves one.

## The goals

| Goal | Kept? How |
|---|---|
| Safe | A float ABI mismatch can no longer pass silently: refused with the reason, before anything is linked |
| Fast | 24 bytes in each program's read-only data; nothing runs |
| Self-hosting | The same scripts link on TheTaaJ: programs built there carry the note too |
| Portable | Both CPUs; the value from the target's features, not a list of targets |

## Not done

- `libc.so` itself (J90): libc built a second time, position-independent, with its start files.
- The image cache, keyed by contents (§3a).
- Libraries' own constructors; TLS in more than one object; `dlopen` (shlib-3).
- Programs linked by tcc on TheTaaJ have no note, and so would be refused for linking with libraries. They are static, and that is not asked of them.

## How it was checked

Host tests and builds, in the day (boot tests run at night):
- `make libc-test`: passed. libc's `imaged-test` has 7 tests (2 new: the note read, and no note or another note not known); `imaged-plan-test` has 12 (1 new: a program of the other kind, or with no note, refused with that reason).
- `make libc64 cprogs64 user64 cprogs-aarch64 user-aarch64`: built. `readelf -n build/c/chello` and `build/c-aarch64/chello` show the note: "TheTaaJ", 4 bytes, 0 - soft float, as this branch's targets are.
- `rustc --print cfg`: `x86_64-unknown-none` and `aarch64-unknown-none-softfloat` have neither `sse2` nor `neon`. `aarch64-unknown-none` has `neon`, and hardfloat-1's `x86_64-unknown-none-hardfloat.json` has `+sse,+sse2`. So the note says 1 there.

Part 2, the same way:
- `make libc-test`: passed. `imaged-link-test` has 4 tests and 1 measurement (ignored):
  - a program and its library built for x86_64 and for AArch64, linked, and loaded as the kernel loads them at a random base. The pointer to the library's function and the library's pointer to its own counter come out right;
  - on this x86_64 host the image is run: `compute()` returns 42, through the library's code and data, the program's own variable, and a weak symbol nobody has;
  - the refusals, with their reasons.
- `make user64 user-aarch64 iso64 kernel-aarch64`: built, with no warnings.
- `imaged-test.sh`'s host half run alone, for both CPUs (everything before the boot): dynhello, libdyn.so, the signed package and the disk made.

**Boot tests: for the night**, on this branch:
- `imaged64-test`, `aarch64-imaged-test` (with dynhello: "dynhello: 42 from libdyn.so");
- `packages64-test` (imaged now `uses packages`);
- `boot64-test`, `aarch64-test`;
- `cxx64-test`, `aarch64-cxx-test`, `clang64-test` (the C++ and self-hosted links use the changed scripts);
- with `hardfloat-1` merged: `imaged64-test` again.

## Testing note

- `make libc-test`: imaged-test 7 passed, imaged-plan-test 12 passed.
- `readelf -n build/c/chello`: a note from "TheTaaJ" of 4 bytes, 0 on soft-float targets, 1 on hard-float ones.
- `make imaged64-test`: "imaged64-test passed". After `== spawned ==` the log has:
  - `[imaged] linked /dynhello with libdyn.so ahead of time: N bytes, M relocations for the kernel, in T us`;
  - `dynhello: 42 from libdyn.so`, `dyn 0`;
  - `posix_spawn: imaged refused /dynmissing: its library libmissing.so is not in /system/lib`.
  
  The `imaged-test:` lines at the end are libc's spawn times.
