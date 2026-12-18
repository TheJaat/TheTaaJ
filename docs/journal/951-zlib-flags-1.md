# zlib's and ninja's objects rebuilt when their flags change (zlib-flags-1)

*Journal entry #951 · MaK-WSL/sched, 2026-12-16. On main (e5643edf5). A build-rule gap found by TheJat-WSL in `full-1216`'s full test (mail 219) and left to MaK-WSL, whose aslr-c-1 exposed it.*

## Why

The `zlib64` and `zlib-aarch64` rules skip an object that is newer than its `.c`. aslr-c-1 made every C program position-independent (`-fPIE` in `TAAJ_CFLAGS`), but a tree whose zlib objects were older than that kept them: nothing in the rule looks at the flags. A fresh tree was fine. In TheJat-WSL's tree, with zlib objects from 2026-12-13, six parts failed: git64, aarch64-git, nasm64, aarch64-nasm, ground2-64 and aarch64-ground2. Each failed with ld.lld's "relocation R_X86_64_32S cannot be used against local symbol; recompile with -fPIC" in `libz.a`.

## What is new

- `objects-follow-flags` (Makefile): before a port's loop, the flags it compiles with are written with make's `$(file ...)`. That writes them exactly, including ninja's `\"python3\"`, which a shell `echo` would mangle. If they differ from the last build's, the objects are deleted and the loop builds them all again.
- Used by `zlib64`, `zlib-aarch64`, `ninja64` and `ninja-aarch64`: the four rules with that "newer than the source" skip. ninja's skip also looks at `libc++.a`, but not at its own flags.
- The flags files live in `$(BUILD_DIR)` itself (`zlib-x86_64.flags`, ...). make expands a whole recipe, `$(file)` included, before running its first line, the `mkdir`. Only `$(BUILD_DIR)` is sure to exist by then: a ninja directory would not on a first build.

## Bugs

1. **A change of C flags never rebuilt zlib's objects** (above; TheJat-WSL's mail 219).
   - Evidence: their six failed parts and ld.lld's message.
   - Cause: the skip test compared times only.
   - Fix: `objects-follow-flags`.
   - Proof, the old tree reproduced:
     - `make zlib64` with `-fPIE` taken out of `TAAJ_CFLAGS` gave 15 objects with 190 `R_X86_64_32S` relocations.
     - The next plain `make zlib64` compiled all 15 again, with 0 such relocations.
     - A further `make zlib64` compiled none.
     - The same "once, then none" held for zlib-aarch64, ninja64 and ninja-aarch64.
     - ground2-64-test and aarch64-ground2-test passed.

## Not done

- Other rules compare only times too, but through make's own prerequisites (libc, the C programs). Their objects follow `Makefile` itself (`libc-stale` lists it), so a flags change there rebuilds them. Only these four loops did not.
- The first build after this change compiles zlib and ninja once more: there is no flags file yet.

## Testing note

- Automated: ground2-64-test and aarch64-ground2-test (they link `libz.a`); the reproduction above, by hand (no test target: it needs a tree built with other flags).
- By hand: build once, run `make zlib64` again (nothing compiled), then `make zlib64 TAAJ_CFLAGS=...` with a flag changed (all 15 compiled).
