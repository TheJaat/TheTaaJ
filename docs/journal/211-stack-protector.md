# The stack protector and stack probes in C programs

*Journal entry #211 · K26 (the `libc` lane, run from TheJat-WSL while TheJat-VM is away; the row is in MaK-WSL's list, the lane in docs/lanes.md). Written by day, with quick checks only. The item: "Stack protector and stack probes in C programs".*

## What was missing

C programs were compiled with `-fno-stack-protector`, and without probes. Rust has both on its own: it checks bounds, and it probes each page of a big frame.

- **A C function that wrote past an array on its stack** overwrote its own return address, and returned to wherever the bytes said.
- **A C function with a frame bigger than a page** moved the stack pointer down past the guard page in one step. Its first write landed below the stack, in whatever was mapped there ("stack clash"), instead of on the guard page that ends a program which runs off its stack. bigmem.c said so: "C does with clang's -fstack-clash-protection". It didn't.

## What it is now

- **`-fstack-protector-strong`** for every C program, C++ program and libc's own C (`TAAJ_STACK_FLAGS`, in `TAAJ_CFLAGS`, `TAAJ_A64_CFLAGS` and `TAAJ_CXXFLAGS`):
  - A function with an array, or a local whose address is taken, copies `__stack_chk_guard` into its frame above its locals as it starts.
  - Before it returns, it compares the copy with the guard. If they differ it calls `__stack_chk_fail`, which writes `stack protector: a function's stack frame was overwritten (stack smashing)` and ends the program by SIGABRT.
  - On both CPUs, for a target that is no system clang knows, the guard is one global, not a word at the thread pointer. Both names are in `libc/src/stack.rs`.
- **The guard is made at random by `_start`,** after the thread pointer and before any C function, the program's or libc's, runs. One running across the change would fail as it returned. Its lowest byte is 0: a string copied past its room stops there and cannot write the guard back as it was.
- **`-fstack-clash-protection`**: a frame bigger than a page is entered one page at a time, each page touched, so the first page past the stack's end that is touched is its guard page.
  - clang takes the option only for the systems it knows (Linux and others). For `x86_64-unknown-none-elf` and `aarch64-unknown-none-elf` it drops it with a warning nobody sees, so it goes straight to the compiler proper: `-Xclang -fstack-clash-protection`. There it works for any target.
  - Frames whose size is known only at run time (VLAs, `alloca`) are probed too.
- **The same flags on TheTaaJ:**
  - the `cflags` file `tools/put-llvm.sh` puts beside TheTaaJ's own clang;
  - `clang-test.sh`'s flags (TheKernel), which must match the host's for the two builds to compare.
- **Cost:** chello is 8 bytes bigger and clib 4 KiB. The check is two loads and a compare in the functions that have arrays; the probes run only in frames bigger than a page.

## Checked

- **`boot64-test` and `aarch64-keys-test`:**
  - They type `clib smash`. It writes 48 bytes into 16 on its stack, and is ended by the protector: `stack protector: a function's stack frame was overwritten (stack smashing)`, then `clib was ended by signal 6 (SIGABRT)`.
  - clib's own run checks that the guard is not the value it has before `_start` makes it, and that its low byte is 0.
- **`make libc-test`** compiles a function with a 100 000-byte frame with each CPU's flags, and fails unless the guard is read and the frame is entered a page at a time (`subq $4096, %rsp` on x86_64, `sub sp, sp, #1, lsl #12` on AArch64). The same check of the old flags finds neither.
- **`bigmem64-test` and `aarch64-bigmem-test`:** 48 MiB deep in 64 KiB frames on a thread's stack, 6 MiB on the main one, 60 threads, and a thread that runs off its stack is still ended. Every 64 KiB frame now probes its pages.
- **`make conformance64-test` and `make aarch64-conformance-test`:** every libc-test program and libc itself is now built with both. Still 66.8% and 65.6%, nothing that passed before fails. On AArch64 two out-of-memory tests that already failed fail differently ("nostart" for "timeout"). That's the known one of the memory lane, where an OOM test takes the disk driver down.
- **`make unsafe-check`.**
- The full `make test64` is for the night: `clang-test` (TheTaaJ's clang with the new flags) and `tcc` among it.

## Not done

- **libc++ and the LLVM port** are built from `TAAJ_CXX_BASE`, which keeps `-fno-stack-protector`. Changing it rebuilds both, and the LLVM port is the night's long build: one change for a night that is ready for it.
- **The crypto crate's C** (Monocypher, BearSSL; `crypto/build.rs`) is linked into Rust programs that have no `__stack_chk_guard`, so it stays without.
- **tcc** has no stack protector. What it compiles has neither.
- **One guard for all threads,** as on every libc that keeps it in a global. A guard per thread, at the thread pointer as on Linux x86_64, would need clang's `-mstack-protector-guard=tls`, and a TCB with room at the offset it reads.

## Testing note

| Do | You should see |
|---|---|
| `clib smash` | `stack protector: a function's stack frame was overwritten (stack smashing)`, then `clib was ended by signal 6 (SIGABRT)` |
| `with files clib` | `library: N checks, all passed`, the guard check among them |
| `make libc-test` | `stack: the stack protector and the probes, in both CPUs' C` |

Automated: `make libc-test` (in `make kernel64-test`); `clib smash` in `boot64-test` and `aarch64-keys-test`; `bigmem64-test` and `aarch64-bigmem-test` (all part of `make test64`).
