# RISC-V 64: the programs and the C library built for it (user-riscv64-1)

*Journal entry #428 · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10. Development only that night: built and host-tested, not booted. On `hardfloat-1` merged with `arch-riscv64-5` (the merge is this branch's first commit, in both repositories), because the programs are built hard float and the RISC-V kernel keeps their FP registers only from `-5` on.*

## What was missing

K169's step 6 had two halves. `arch-riscv64-4` did the kernel's: user mode, `ecall`, signals. The programs' half was still missing. `user/` and libc had nothing for a third CPU: no system call, no thread pointer layout, no `setjmp`, no floating-point environment and no signal entry. And nothing in the Makefile built them for RISC-V.

## What was done

**The target: `riscv64gc-unknown-none-elf`.** Rust ships this target with F and D on and the lp64d ABI (doubles passed in fa0-fa7), so it is already hard float, as `hardfloat-1` makes the other two CPUs. Its core and alloc are built from source by the `[unstable] build-std` that `hardfloat-1` added. Two things differ from the PC:
- `long double` is IEEE's 128 bits, done in software, as on AArch64.
- The ELF header itself says "double-float ABI" (`e_flags` 0x5: RVC, double). RISC-V is the one CPU of the three whose files say so.

**`user/`:**
- `syscall6` uses `ecall`: the number in a7, the arguments in a0-a5, the answer in a0. The kernel returns every other register as it found it (`arch-riscv64-4`).
- `.cargo/config.toml` links as AArch64 does: a static PIE, 4 KiB pages in the file, segments 64 KiB apart.

**Programs** (cfg blocks for the third CPU, nothing else changed):
- `hello` says "in user mode".
- `cli` tries `csrci sstatus` (an illegal instruction in user mode).
- `debug` gets RISC-V's register names and breakpoint. `abi::debug::BREAKPOINT_RISCV64` is `c.ebreak`, two bytes. It never covers more than the instruction it replaces; the four bytes of `ebreak` would cover half of the next instruction after a compressed one.
- `regs`, which was AArch64-only, now checks RISC-V too.
  - **At the start:** 28 registers must be zero (all but sp, a0 and a1), and the stack must be 16-aligned.
  - **The round trip:** 25 registers and sp must come back unchanged through system calls and timer interrupts.
  - RISC-V cannot compare a register with an immediate. Each check subtracts the value it expects (`addi`, 12 bits, hence 0x400 + n and 0x600 + n) and adds `snez` of the difference to the count.
  - This is the boot-time proof of the "no register leaks" point of `arch-riscv64-4`.

**libc's Rust half:**
- **Thread-locals (`threads.rs`).** RISC-V's ELF ABI is variant I with no gap: the TLS block starts at tp itself, placed by its address modulo its alignment, as lld counts. The TCB, two words, goes below tp, and its first word is the thread's record. tp is `align` bytes into the area, at least 16, and the area is aligned to `align`.
- **`current()`** reads tp, then the word at tp - 16.
- **`uname`** says `riscv64`.

**libc's C half:**
- **binary128.** `long double` arithmetic (`fp128.c`, TCC's soft binary128) is shared with AArch64, as are complex `long double` (`__multc3`/`__divtc3`) and printf's `long double` (`format.c`). Each needed only `|| defined(__riscv)`. The `ld128` libm parts are built for RISC-V too (`LIBC_C_RV64 = LIBC_C_A64`).
- **`setjmp`/`longjmp`.** `jmp_buf` holds 26 words: s0-s11, ra, sp, and fs0-fs11, the callee-saved FP registers of lp64d.
- **`fenv`** works on fcsr: flags in bits 0-4, rounding in `frm`. The constants are musl's. RISC-V has no FP traps to mask.
- **The signal entry** (`signal.c`) keeps f0-f31 and fcsr around the handler, as AArch64's keeps q0-q31 and FPSR/FPCR. A thread that never used FP takes one first-use trap there (`arch-riscv64-5`).
- **musl's spin hint** is Zihintpause's `pause`, written as its word. On a core without the extension that word is a `fence` that orders nothing.

**The Makefile:**
- `user-riscv64` builds the same programs as AArch64 (`USER_RV64_BINS`).
- `cprogs-riscv64` builds the C library and the C programs at 4 MiB. Its flags are `-march=rv64gc -mabi=lp64d -mcmodel=medany`, plus the stack protector and stack-clash probes as everywhere else.
- Neither is in `test64` yet. The RISC-V kernel does not embed programs yet; that is the next step.
- `tools/unsafe-check.sh` now lints libc for RISC-V. `user/` for RISC-V cannot be linted until the crypto crate builds for it (below).

**The FP selftest on RISC-V.** `hardfloat-1`'s `selftest/fpu.rs` (in every boot) had no RISC-V version, so the merged kernel did not build for RISC-V. This was found when `make unsafe-check` failed. The RISC-V version:
- loads and stores f0-f31 and fcsr;
- checks that a new thread's registers are *off* (sstatus.FS) before anything turns them on, which is RISC-V's form of "a new thread starts clean";
- turns them on for its kernel threads with `fp_first_use`, since the kernel's own traps have no first-use path as a program's have.

## Bugs

1. **The RISC-V kernel did not build once `hardfloat-1` and `arch-riscv64-5` met.**
   - **Evidence:** `make unsafe-check`: "cannot find value `VECTORS` in this scope" (`selftest/fpu.rs`, four errors), for `riscv64imac-unknown-none-elf`.
   - **Cause:** the FP selftest is written per CPU, for x86_64 and AArch64, and the two branches were written apart.
   - **Fix:** the RISC-V version above.
   - **Proof:** `make kernel-riscv64` and `make unsafe-check` pass. The selftest itself runs only at boot (Risks).
2. **musl's lock spin hint did not assemble for RISC-V.**
   - **Evidence:** `random.c`: "unrecognized instruction mnemonic", four times. `yield` is AArch64's.
   - **Fix:** a RISC-V case.
   - **Proof:** `make cprogs-riscv64` builds the C library and all 26 C programs.
3. **In `arch-riscv64-5`'s journal, a Risk was wrong.** It said no CPU keeps a signal handler's FP registers apart. libc's signal entry does, on x86 and AArch64. Corrected there, and RISC-V's entry was added here.

## Agreed with another lane

- **`crypto/build.rs` (TheJat-WSL's).** It compiles Monocypher and BearSSL for the target, and knew only x86_64 and AArch64. For any other target it used the host's flags, so the RISC-V link failed ("libcrypto...rlib(src_monocypher.o) is incompatible"). All of `user/` and libc depend on `crypto`, so no RISC-V program linked.
  - **Asked:** mailbox 125.
  - **Answered:** TheJat-WSL said yes (their 22), and the RISC-V arm is committed on this branch as written: `--target=riscv64-unknown-elf -march=rv64gc -mabi=lp64d`, with the freestanding flags the other two get. They asked for one check after the merge: `make crypto-ct-test` on x86-64, to show the new arm changes nothing there (listed for the night below).
  - **Before the yes:** `user-riscv64-2` built without the arm, by naming `tools/riscv64-cc.sh` as `CC`.

## Risks (known only by running)

- None of this has run: no RISC-V program has been loaded yet. The thread-local layout, `setjmp`, `fenv`, the signal entry and `regs`'s counts are assembled and disassembled, not executed.
- The thread-local offset (tp at the block, aligned by its address) follows lld's RISC-V rule as read, not as measured. `errno` is a field of the thread's record, reached through the TCB word below tp, so the first C program that sets it checks the TCB. No program here has a `_Thread_local` of its own yet (C++'s `thread_local` is emulated), so the block's placement waits for one: a small check program for the RISC-V boots is listed for the next step.
- `c.ebreak` as the debugger's breakpoint assumes the C extension, which every rv64gc machine has.

## Testing note

All built with this machine's LLVM 18.1.3, as on the other laptops.

- **RISC-V builds:**
  - `make user-riscv64`: all 118 programs, with `crypto/build.rs`'s RISC-V arm (committed after TheJat-WSL's yes).
  - `make cprogs-riscv64`: libc.a and the C programs; ELF flags "RVC, double-float ABI"; `regs`'s `_start` disassembled.
  - `make kernel-riscv64`: builds.
- **The other CPUs, nothing broken:** `make user-aarch64`, `cprogs-aarch64` and `libc64` build; `cargo check` for the PC's programs passes.
- **Lints and host tests:**
  - `make unsafe-check`: clean, now with libc for RISC-V.
  - `make libc-test`: passes.
  - The kernel's host tests: 347 passed.
  - `abi`'s tests: passed (`BREAKPOINT_RISCV64`).
- `make crypto-ct-test` on x86-64, with the arm, on this branch: passed ("every branch is one that was read").
- **For the night, after the merge:** `make crypto-ct-test` on x86-64 again, TheJat-WSL's check that the RISC-V arm in `crypto/build.rs` changes nothing for the PC. Also `make riscv64-test` (the FP selftest now runs on RISC-V), and `aarch64-test` and `test64` as for any change to libc's shared files.
