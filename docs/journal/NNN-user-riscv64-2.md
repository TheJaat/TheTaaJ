# RISC-V 64: the first programs, built into the kernel (user-riscv64-2)

*Journal entry #NNN · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10. On top of `user-riscv64-1`. Development only that night: built and host-tested, not booted; the boots are listed for the night.*

## What was missing

`user-riscv64-1` built the programs and the C library for RISC-V, but nothing ran them. The RISC-V kernel embedded no programs: every `program!` was empty. Its boot ended with "programs are its next step". Two things also stood in the way:
- The ELF loader would have refused every RISC-V program. Reading it for this step showed it knew only two CPUs.
- No program linked until the crypto crate knows RISC-V, which is TheJat-WSL's change to make (mailbox 125). The coordinator asked that tonight's boot not wait for that answer.

## What was done

**The ELF loader (`kernel64/src/elf.rs`)**:
- `NATIVE_MACHINE` is `EM_RISCV` (243) on RISC-V. It was x86_64's (62) for every CPU but AArch64.
- `R_RELATIVE` is `R_RISCV_RELATIVE` (3) on RISC-V. It was x86_64's 8, so every position-independent RISC-V program would have been refused for "a relocation the kernel does not do".
- A RISC-V program's `e_flags` must say the lp64d float ABI and not RV64E. A soft-float program would look for its double arguments in integer registers where none were put, so it is refused as a program for another CPU (`WrongMachine`). This is the check `hardfloat-1` makes in the build, here at load time. RISC-V is the one CPU whose files say their float ABI.

**The first programs (`programs.rs`)**: on RISC-V, `program!` gives the file for seven names: hello, peek, cli, memro, spin, heapcheck and regs. Every other name gives nothing, and those programs come with a disk. `USER_CHECK` is AArch64's list (`regs` included) plus `ctls`, a C program.

**`ctls`** (`libc/programs/ctls.c`, new, written for any CPU) checks the C library's thread-local storage, which `user-riscv64-1` laid out for RISC-V. Each check sets its own bit in the exit code, so it needs no terminal:
- the main thread's initial values (`.tdata`) and zeros (`.tbss`);
- a 64-byte-aligned variable on 64 bytes;
- a new thread starting with the initial values, at its own address;
- each thread's writes staying in its own copy;
- `errno` per thread.

It builds for the PC too.

**The boot (`boot_riscv64.rs`)**: after the threads' checks, `selftest::user()`, the same check as on the other CPUs:
- every program in `USER_CHECK` runs twice;
- each must end with its exit code or be killed;
- every frame and TLB tag must come back;
- one program is loaded eight times at random places (ASLR).

`riscv64-test.sh` now expects its two lines in each of the four machines' boots. The fault kernels run the programs too, before their fault, but are checked only for the fault.

**Building without the crypto arm (`tools/riscv64-cc.sh`, the Makefile)**:
- `crypto/build.rs` runs `$CC`. For a target it does not know, it adds only `-fPIC` and its includes.
- The Makefile's RISC-V rules therefore name this script as `CC`. It is clang for rv64gc and lp64d, freestanding, with libc's headers: what the arm asked for in mailbox 125 would add.
- So every RISC-V program builds now, with `crypto/` untouched. Once the arm is in, the flags are given twice, the same both times, and the script can go.

**The Makefile:**
- `kernel-riscv64` first builds only the seven programs and `ctls`, so the RISC-V kernel's build stays short on every machine. `make user-riscv64` still builds all 118 programs.
- `cprogs-riscv64` builds `C_RV64_PROGRAMS`: AArch64's C programs and `ctls`.

## Bugs

1. **The ELF loader took every non-AArch64 kernel for a PC.**
   - **Evidence:** reading `elf.rs` for this step. `#[cfg(not(target_arch = "aarch64"))]` chose `EM_X86_64` and x86_64's `R_RELATIVE` for RISC-V too.
   - **Effect, had it booted:** every RISC-V program refused as `WrongMachine`.
   - **Cause:** written when there were two CPUs.
   - **Fix:** a value per CPU, with no "everything else" case, so a fourth CPU fails to build until it says its own.
   - **Proof:** the host test `a_program_is_only_for_the_machine_asked_for` now covers RISC-V both ways. A new test, `a_risc_v_program_must_pass_doubles_in_the_fp_registers`, checks the flags. The boot is for the night.

## Risks (known only by booting)

- This is the first time any program runs on RISC-V: the whole of `arch-riscv64-4` and `-5`.
- `regs` prints its own lines, but the check is its exit code.
- `ctls`'s TLS segment happens to start on its alignment (0x430880, aligned on 64). So the layout's "address modulo alignment" case is not exercised by this file; the rule was checked against lld's source for RISC-V.
- If a stale crypto build from before `RV64_CRYPTO_CC` is left in `user/target` or `libc/target`, it is not rebuilt by itself: cargo does not watch `CC`. A fresh tree is right. Touching `crypto/build.rs` makes it rebuild.

## Testing note

- `make kernel-riscv64`: builds the seven programs, `ctls` and the kernel, with `crypto/build.rs` as on `main`, untouched. `ctls`'s TLS segment: 0xac bytes, aligned on 0x40.
- The kernel's host tests: 348 passed, including the two loader tests above.
- `make unsafe-check`: clean.
- `cargo check` of the AArch64 and x86_64 kernels: clean.
- `make cprogs64 C_PROGRAMS=ctls`: `ctls` builds for the PC.
- **For the night:** `make riscv64-test`. Every boot must now say `[selftest] user: hello exited 42, spin, heapcheck, regs and ctls exited 0, peek, cli and memro were killed; 16 processes, nothing leaked`, then the ASLR line.
