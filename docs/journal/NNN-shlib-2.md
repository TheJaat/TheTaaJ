# Every program says which float ABI it was built for, and imaged refuses to link the other kind (shlib-2, first step; K216 with hardfloat-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-10. On `imaged-1`. **Merge order assumed:** `spawn-3`, `shlib-1`, `imaged-1`, then this; `hardfloat-1` (Track F) before or after - either works (below).*

## Why

Track F's `hardfloat-1` moves every user program and libc to hard float: SSE2 on x86_64, FP/SIMD on AArch64. That changes libc's float ABI: a `double` is passed in an XMM or V register, not in a general one. ELF has no field for this. A program built soft float and a library built hard float link without a word, and then each reads garbage where the other put a float.

The coordinator asked for two things before shlib-2 links anything:
- every shared object built with the same targets and libc;
- a guard that a loader can check, refusing a mismatch with a clear reason.

## What was done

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

## The rule for shared objects (docs/shared-libraries.md §5a)

Every shared object TheTaaJ ships is linked with `user.ld`'s rules and the same libc, so it carries the note. When shlib-2 links a program with its libraries, imaged checks each of them as it checks the program: one of the other kind, or with no note, and the program is refused, naming that library.

## Bugs

## The goals

| Goal | Kept? How |
|---|---|
| Safe | A float ABI mismatch can no longer pass silently: refused with the reason, before anything is linked |
| Fast | 24 bytes in each program's read-only data; nothing runs |
| Self-hosting | The same scripts link on TheTaaJ: programs built there carry the note too |
| Portable | Both CPUs; the value from the target's features, not a list of targets |

## Not done

- Linking ahead of time itself (DT_NEEDED, relocations, `libc.so`): the rest of shlib-2.
- Programs linked by tcc on TheTaaJ have no note, and so would be refused for linking with libraries. They are static, and that is not asked of them.

## How it was checked

Host tests and builds, in the day (boot tests run at night):
- `make libc-test`: passed. libc's `imaged-test` has 7 tests (2 new: the note read, and no note or another note not known); `imaged-plan-test` has 12 (1 new: a program of the other kind, or with no note, refused with that reason).
- `make libc64 cprogs64 user64 cprogs-aarch64 user-aarch64`: built. `readelf -n build/c/chello` and `build/c-aarch64/chello` show the note: "TheTaaJ", 4 bytes, 0 - soft float, as this branch's targets are.
- `rustc --print cfg`: `x86_64-unknown-none` and `aarch64-unknown-none-softfloat` have neither `sse2` nor `neon`. `aarch64-unknown-none` has `neon`, and hardfloat-1's `x86_64-unknown-none-hardfloat.json` has `+sse,+sse2`. So the note says 1 there.

**Boot tests: for the night**, on this branch: `imaged64-test`, `aarch64-imaged-test`, `boot64-test`, `aarch64-test`, `cxx64-test`, `aarch64-cxx-test`, `clang64-test` (the C++ and self-hosted links use the changed scripts), and with `hardfloat-1` merged: `imaged64-test` again.

## Testing note

- `make libc-test`: imaged-test 7 passed, imaged-plan-test 12 passed.
- `readelf -n build/c/chello`: a note from "TheTaaJ" of 4 bytes, 0 on soft-float targets, 1 on hard-float ones.
