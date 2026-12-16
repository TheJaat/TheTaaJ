# C programs put at random, and debuggers told where (aslr-c-1)

*Journal entry #844 · MaK-WSL, 2026-12-15. On `users-3` (5540e7c3a1). K25's last part for C: the Rust programs have been position-independent since K25; the C programs were still linked at 4 MiB, the same place at every start.*

## What changed

1. **A debugger is told where the program is** (step 1). Done first because without it, step 2 would have broken debugging: gdb and lldb would have looked for every symbol of a moved program where it was linked.
   - The kernel: a new debug op, `IMAGES` (12). It writes up to `c` load biases at `b` (image 0 is the program, then its libraries in load order) and returns how many there are. `process::image_biases` reads them from the process's images, as `image_object` reads their files.
   - `gdbremote`: `Debugee::load_bias()` (None by default), and `qOffsets` answered `Text=B;Data=B;Bss=B` from it. When the bias is not known, the answer is empty (not supported), and the debugger takes the addresses as linked, as before.
   - `debugserver`: the bias from IMAGES, image 0's.
   - `stepcheck` (the kernel's debugger self-test): stepee started twice more, each stopped at its entry. Each time there is one image and its bias is a whole number of pages. A call with room for none still says how many, and a call with room for two writes only one. The entry minus the bias, where stepee was linked to start, is the same both times. Its line: `[stepcheck] IMAGES: biases ... and ..., the entry linked at ... both times`.
2. **The C programs are PIEs** (step 2).
   - `TAAJ_CFLAGS`, `TAAJ_A64_CFLAGS`, `TAAJ_RV64_CFLAGS`: `-fPIE` for `-fno-pic`.
   - `TAAJ_LDFLAGS` (and so the AArch64 and RISC-V flags made from it): `-pie --no-dynamic-linker -z text`, as the Rust programs' links. Each program then carries its own relocations, `R_*_RELATIVE` only, which the kernel's loader already applies. `-z text` refuses at link time any relocation in code, rather than making code writable.
   - libc's Rust half: `relocation-model=pie` on all three CPUs. Code that names absolute addresses cannot go into a PIE with `-z text`.
   - `tools/build-libc-so.sh` replaces `-fPIE` (or `-fno-pic`) in the flags it is given.
   - Everything built with these flags is now a PIE: the C programs, `make`, tcc, nasm, git, python and the conformance suite.
   - C++ and LLVM (`TAAJ_CXX_BASE`, `TAAJ_LLVM_*`, put-llvm.sh, build-rustc.sh) stay at 4 MiB. They link the same libc.a, which works either way.
   - `clib` says where its code is: `library: this program's code was put at random (main at ...)` when `main` is in the terabyte from 4 GiB, where the kernel puts a PIE's code. Otherwise it says the code is where it was linked. `EXPECT_C` (boot64-test and the AArch64 key test) wants the first.

## Bugs

1. **The debugger tests looked for the program's entry at the address it was linked at.**
   - Evidence: step 2's run (1ecafe2f4b, 04:24 to 04:29Z). `debugserver64-test`, `lldb64-test` and `aarch64-lldb-test` all failed with "debugserver did not start the program stopped at its entry (0x400180)". debugserver had said `stopped at its entry 0x668a351180`. gdb in the same run found `rip 0x668a351180 <_start>`, stopped at `main` and `twice` by file and line, and watched `counter`; lldb found `debugee`_start` at its own random address and stopped in `square(n=6)`.
   - Cause: `debugserver-test.sh` and `lldb-test.sh` compared the stop with the ELF's entry, which only holds for a program that runs where it was linked.
   - Fix: both take the address debugserver says. Its distance from the ELF's entry must be whole pages (the bias; 0 with "aslr=off"), and gdb or lldb must stop there *and name it `_start`*. That is a stronger check than before: a debugger names the address only if `qOffsets` moved the symbols by the bias.
   - Proof: the new checks match the failed run's logs on all three; the tests' rerun (c37a145dc, 2026-12-15 13:10 to 13:14Z, built from nothing): `debugserver64-test` (118 s), `lldb64-test` (38 s) and `aarch64-lldb-test` (102 s) passed. All 85 C programs were PIEs with only RELATIVE relocations. stepcheck's IMAGES gave two different biases on each of its ten lines, the entry linked at 0x400000 both times.

## How I checked it

- `cd gdbremote && cargo test`: 26 passed, one of them new (`qoffsets_says_where_the_program_was_put`: a bias, and 0 said as 0). The program without the new calls gets an empty `qOffsets`. Control: with the server's `qOffsets` line taken out, the new test fails.
- `cargo check --release` of the kernel for x86_64 and AArch64; of `debugserver` and `stepcheck`.
- Step 1 (8cdc0a1f1e), 2026-12-15 04:13 to 04:20Z, under the lock: `debugserver64-test` (194 s), `lldb64-test` (34 s) and `aarch64-lldb-test` (196 s) passed. Their debugee is a C program still at 4 MiB, so gdb and lldb got `qOffsets` 0 and found everything where it was. The kernel's self-test said, on x86-64 and AArch64:
  ```
  [stepcheck] IMAGES: biases 0x7630ba8000 and 0x41fef13000, the entry linked at 0x400000 both times
  [stepcheck] IMAGES: biases 0xbae03c000 and 0xc3299d8000, the entry linked at 0x400000 both times
  ```
  stepee was put somewhere new at each start, and IMAGES' bias brought each back to where it was linked.
- Step 2 (1ecafe2f4b), 04:20 to 04:47Z, under the lock, built from nothing (`build/c`, `build/c-aarch64`, `build/c-riscv64` deleted first and after: make does not rebuild on new flags):
  - `make cprogs64 cprogs-aarch64 cprogs-riscv64` in 201 s; the 87 C programs for TheTaaJ are ELF type DYN with only `R_*_RELATIVE` relocations. (Two more were flagged, `host-cprimes` and `host-cwords`: Linux programs, built for the host to compare with. Left out of the check now.)
  - `boot64-test` (705 s) and `aarch64-keys-test` passed: `EXPECT_C`'s every C program ran, clib's new line "this program's code was put at random" with it.
  - `thread64-test` and `aarch64-thread-test` passed: `threads`, a C program with threads and thread-local storage, at a random place.
  - The debugger tests failed on their own check: bug 1.
  - stepcheck's IMAGES line in every boot: ten pairs of biases, every pair different, the entry at 0x400000 each time.

## Not done

- C++ and LLVM programs, and the programs clang builds on TheTaaJ itself (put-llvm.sh's flags), are still linked at 4 MiB.
- gdb is told only the program's bias. A program's libraries (shlib) need gdb's library list (`qXfer:libraries`), from IMAGES' other entries.

## Testing note

- `stepcheck`'s IMAGES line is in every boot's log, from the kernel's self-test, on x86-64 and AArch64.
- `clib` in `EXPECT_C`: "library: this program's code was put at random".
