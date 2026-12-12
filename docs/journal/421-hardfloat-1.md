# Hard float for every program (hardfloat-1)

*Journal entry #421 · MaK-WSL/desktop (Track F, wave 7 of 2026-12-10): the coordinator's item from gl-2's finding. Stacked on `gl-2`. Boot tests: for the night (the full x86_64 and AArch64 sweep, below); the user's rule since 2026-12-04 is "develop in the day, test at night".*

## What was missing

- **User programs and libc's Rust half were soft float.** `user/` and `libc/` were built for `x86_64-unknown-none` and `aarch64-unknown-none-softfloat`, whose ABI keeps floats in general registers. Every f32 add, multiply and compare was a library call.
  - **The cost:** gl-2 measured TheTaaJ drawing 20-30 times slower than the host on the same CPU under KVM.
  - **The reason given:** both cargo configs said "the kernel does not save FPU state on a switch yet". That had not been true since entry 069 (fxsave) and sched-6 (xsave).
  - **C was already hard float:** clang's `x86_64-unknown-none-elf` keeps the SysV float ABI (entry 069).
- **No test proved the kernel's half** on the machine: that every thread's FP and vector registers are its own, and that a new thread starts clean. Only the switch code said so.

## What was done

### Step 1: the kernel's half, proved (TheKernel `f5b285a`)

**What the kernel does, read in the code:**
- `switch_context` saves and loads the whole FP and vector state on every switch, on both CPUs:
  - x86_64: `xsave64`/`xrstor64` of every part XCR0 has, or `fxsave64`/`fxrstor64` without XSAVE;
  - AArch64: v0-v31, FPCR and FPSR.
- A new thread's block is the reset state.
- The kernel itself is soft float, so between entry and switch nothing touches these registers. This is why interrupts and faults need no save of their own.
- **Signals:** the kernel delivers them without touching FP. libc's trampoline (`__taaj_signal_entry`, `libc/c/signal.c`) saves the whole block (xsave/fxsave; q0-q31 with FPSR and FPCR) before the handler and loads it after.

**`[selftest] fpu`, at every boot** (`kernel64/src/selftest/fpu.rs`, in `selftest::threads`):
1. **A new thread starts clean.** The second thread is made only after the first has filled every register, and must find the reset state:
   - x86_64: all XMM 0, MXCSR 0x1F80, x87 control word 0x037F;
   - AArch64: all V 0, FPCR and FPSR 0.
2. **Each thread keeps its own across preemption.** Two threads are pinned to CPU 0 and never yield.
   - Each fills every vector register with its own values: 16 XMM or 32 V.
   - Each sets its own rounding mode, round down or up, in MXCSR and the x87 control word, or in FPCR, plus FPSR flags on AArch64.
   - A thread sees the other's counter move only after it was switched out and back. It then checks every register against its values.
   - At least 8 switches each, within 5 s.

The register loads and stores are a few lines of assembly per CPU. `check-boot.sh` and `aarch64-test.sh` require the line.

**Proved by kernels that lack the save (scratch builds, never pushed):**

| Kernel | Boots | Which check fired |
|---|---|---|
| The real one (`368b704f`) | `smp64-test` (20, 2, 1 CPUs), `aarch64-test` (33 boots): all pass | none - "across 8 and 8 switches" (x86), "8 and 8" or "9 and 8" (AArch64) |
| **Scratch 1:** the switch loads no FP state (x86: the four save/load instructions `nop`; AArch64: the 18 loads out) | x86 20 CPUs; AArch64 33 boots | **check 1**, every boot: `a new thread's FP registers are not the reset state (thread 1)` (fpu.rs:211) |
| **Scratch 2:** new threads made clean by the trampoline (x86: `fninit`, MXCSR 0x1F80, `pxor` of XMM0-15; AArch64: `movi` of v0-v31, FPCR and FPSR 0), but the switch neither saves nor loads | x86 at 1, 4 and 20 CPUs; AArch64 33 boots | **check 2**, every boot: `thread 0's FP registers changed across a switch` - it found thread 1's own values (x86: MXCSR 0x5F80, x87 0x0B7F; AArch64: FPCR 2<<22, FPSR 2) |

So each check fails on the kernel it is there for, and passes on the real one.

### Step 2: the programs hard float

**The ABI change:**
- A Rust function's f32 and f64 arguments and results move from general registers to XMM0-7 (x86_64) and V0-7 (AArch64), as C has always passed them.
- Nothing else in the ABI changes: integers, pointers, structures, the stack and the red zone (still off) stay as they were.

**Where Rust meets C, nothing changes either:**
- libc's Rust half exports no function with a float argument or result. strtod's helpers (`__taaj_parse_double`, `__taaj_parse_float`) return the number's bits as an integer, which both ABIs pass alike.
- The Rust half's maths and soft-float helpers stay hidden from C (`LIBC_RUST_PRIVATE`), so C keeps its own.
- So no program can be linked with two float ABIs. This held before this branch, and holds after.

**Targets:**
- **x86_64:** `targets/x86_64-unknown-none-hardfloat.json`. It is rustc 1.100's own `x86_64-unknown-none` spec with `"features": "+sse,+sse2"` instead of the soft-float list, and no `"rustc-abi": "softfloat"`; nothing else differs (a diff against `rustc --print target-spec-json`).
  - Rust ships no hard-float bare-metal x86_64 target.
  - Turning SSE on in `x86_64-unknown-none` makes rustc 1.100 warn "target feature `sse` must be disabled ... will become a hard error".
  - So core and alloc are built for the spec from the pinned toolchain's `rust-src`: `[unstable] build-std` in the cargo configs, `compiler-builtins-mem` for memcpy as before.
  - It is the same rustc 1.100.0, not a nightly. It needs `RUSTC_BOOTSTRAP=1`, which the Makefile gives (`USER_CARGO`). Without it, cargo says "-Zjson-target-spec".
  - SSE2 is the baseline every x86_64 CPU has; AVX is not assumed.
- **AArch64:** Rust's own `aarch64-unknown-none`, hard float with NEON. core and alloc are built from source here too (the same cargo configs).
- **The kernel stays soft float on both:** `x86_64-unknown-none`, `aarch64-unknown-none-softfloat`.

**Files:**
- `user/` and `libc/`'s `.cargo/config.toml` and `rust-toolchain.toml` (now with `rust-src`).
- The Makefile: `USER_TARGET`, `USER_A64_TARGET`, `USER_CARGO`, and the paths `USER_BIN`, `A64_USER_BIN`, `LIBC_RUST_A`, `LIBC_A64_RUST`.
- `kernel64/src/programs.rs`: the embedded programs' paths.
- `tools/unsafe-check.sh`; `tools/setup-wsl.sh` (rust-src and the AArch64 target).

**Rebuilt together, nothing mixed:**
- **libc.a:** its staleness check sees the new `LIBC_RUST_A`.
- **C and C++ programs:** linked again on every build.
- **TCC:** `build-tcc.sh` rebuilds when libc.a is newer; its output was SysV hard float already.
- **`rusthello`** (Rust std, `ports/rust/*-taaj.json`, hard float already): cargo does not see libc.a change, so the rule now removes cargo's copy when libc.a is newer, and it is linked again.
- **The LLVM port** (clang, ld.lld, llc for TheTaaJ): `tools/build-llvm.py` links each tool again when a file its link command names is newer, and `libc.a` is one (`TAAJ_LLVM_LINK`). Checked for this branch; nothing to add.
- **The on-target rustc** (`rustc64`): x.py's cargo is given `libc.a` only by `-L` and would have kept the old link. `tools/build-rustc.sh` now:
  - keeps the hash of the libraries rustc was linked with (`libc.a`, `libc++.a`, libunwind) in `build/taaj-rustc-linked-with`;
  - on a different hash, or no record, removes cargo's linked `rustc-main` and its stage 2 copy before step d, so cargo must link rustc again, and stops if x.py then makes none;
  - with `check-libs`, which `rustc64-test` runs first, refuses a rustc linked with other libraries than the build's.
  So the night's build links rustc again, once, and a mismatch can no longer pass unnoticed.
- **No prebuilt object** is committed, and every user-space object is built from source.

**Nothing can join a soft-float side and a hard-float side:**
- **No shared library or loaded object exists.** Every program is one static file, loaded whole by the kernel. libc's `dlopen` opens only the program itself and `dlsym` finds nothing (`libc/src/dynamic.rs`); there is no dynamic linker.
- **shlib-1 (K216, not merged)** so far adds only the prepared-image request (`idl/imaged.idl`), not shared objects. When it builds them, they must be built for `USER_TARGET` and `USER_A64_TARGET` with this `libc.a`. ELF has no float-ABI flag on either CPU, so nothing at load time could tell the two apart: the one build is the guarantee. That lane was told (mailbox).
- **The kernel ABI passes no floats.** `kernel/abi` has no `f32` or `f64`. System calls take and return integers and addresses; messages are bytes. The kernel saves user FP state but never reads it as numbers. A signal frame carries no FP state from the kernel either: libc's trampoline saves it.

### Measured

**BEFORE:** soft float, step 1's commit with the same gldemo (`b1c8e392`, scratch). **AFTER:** hard float. KVM, MaK-WSL, under the lock.

| | Soft float (before) | Hard float (after) |
|---|---|---|
| gldemo's cube, 320x240 (`gui64-test`) | 16.5-16.6 ms a frame, 49-50 shown a second | **1.86-1.95 ms**, 100-102 a second (the window's pace) |
| gldemo scene (52 triangles, per-pixel light) | 117.4 ms a frame, 8 a second | **6.1 ms**, 99 a second |
| TrueType glyphs (`gldemo text 20`: 27 Hebrew letters at 9-14 px, best of 20) | 21,896 ns a glyph | for the night |
| ipcbench, no floats (PC, 1 CPU: round trip between programs, median) | 5,856 ns (table below) | for the night |
| Boot to the shell (`[shell] ready`, 4 CPUs, from QEMU's start, median of 5) | 8.98 s (8.80-9.47) | for the night |

**Where the after numbers come from:**
- The hard-float cube and scene are the first hard-float boot (`f0d630f3`), the same day.
- The after half of the back-to-back measurement was waiting for the lock when the day's rule stopped new boots. It was cancelled, and the night runs it: the same commands, `gui64-test` and `ipcbench64-test` and five timed boots, on `57c5e463` and later.
- The scene is now at the host's speed (5.3 ms, gl-2's journal entry): 19 times faster than soft float.

The soft-float ipcbench table, for the night's comparison:

| Machine | CPUs | Round trip, two programs (median, 99%) | Round trip, two threads | Messages, 1 KiB | Shared memory | 4 clients: a server of 1 thread, of 4 (requests/s) |
|---|---|---|---|---|---|---|
| PC (kvm) | 1 | 5856 ns, 18076 ns | 5816 ns, 12151 ns | 252 MB/s | 9743 MB/s | 16913, 16306 |
| PC (kvm) | 2 | 47285 ns, 107971 ns | 37052 ns, 73656 ns | 441 MB/s | 6796 MB/s | 13467, 23191 |
| AArch64 (emulated) | 1 | 102624 ns, 297184 ns | 41232 ns, 129952 ns | 12 MB/s | 673 MB/s | 4389, 4371 |
| AArch64 (emulated) | 2 | 183616 ns, 373440 ns | 168256 ns, 319072 ns | 101 MB/s | 756 MB/s | 8129, 9430 |

**Program sizes** were not compared on the same source: this tree's soft-float builds are of earlier commits.

## Bugs

1. **Every user program was soft float with no reason left.**
   - **Evidence:** gl-2's 20-30 times slower than the host. Both cargo configs said the kernel did not save FP state, but `switch_context` has saved it since entry 069 (fxsave64) and sched-6 (xsave64).
   - **Cause:** the note was never updated when the kernel learned to save.
   - **Fix:** step 1 proves the save on the machine; step 2 builds the programs hard float.
   - **Proof:** the table above (the scene 117 ms to 6.1 ms), and the selftest with its two failing kernels.
2. **`rusthello` could be left linked with an old libc.a.**
   - **Evidence:** its rule runs cargo with libc.a given only by `-L`, and cargo's fingerprint does not include such libraries, so a new libc.a left the old link.
   - **Cause:** found reading every link of libc.a for this branch.
   - **Fix:** the rule removes cargo's copy when libc.a is newer than the program (Makefile, `rust-hello`).
   - **Proof:** for the night's sweep (`std64-test`, `aarch64-std-test`).
3. **The on-target rustc would have kept the soft-float libc.a.**
   - **Evidence:** `build-rustc.sh` copies `libc.a` into `taaj-lib/x86_64` and x.py's cargo links rustc against it by `-L` only, so cargo's freshness check never sees a new `libc.a`. Found on the coordinator's question before pushing.
   - **Cause:** the same as bug 2, in x.py's build.
   - **Fix:** the linked-with record, the relink and `check-libs` (What was done).
   - **Proof:** `build-rustc.sh check-libs` in this tree, which has no rustc record, refuses with the message. The relink itself runs for the night (`rustc64-test`).
4. **The first scratch kernel could not prove the switch check.**
   - **Evidence:** on scratch 1, every boot stopped at check 1, so check 2 never ran.
   - **Cause:** a kernel that loads nothing also gives new threads nothing clean.
   - **Fix:** scratch 2 gives new threads a clean state in the trampoline and skips only the switch's save and load.
   - **Proof:** check 2 fired on every scratch-2 boot (the table).
5. **`libc/Cargo.lock` was not committed with the new `ttf` crate.**
   - **Evidence:** Track D's ready-check, 2026-12-10: "libc/Cargo.lock is not in step with its Cargo.toml". A build had to write the lock, leaving the tree changed, and merge-item.py merges nothing in that state.
   - **Cause:** libc's lock covers the workspace's crates, and this branch added `ttf`. Each build here wrote its entry, and I restored the file every time (`git checkout -- libc/Cargo.lock`), taking a lock this branch's own crate had changed for drift.
   - **Fix:** `cargo metadata --offline` in `libc/`, and the lock committed, then merged forward through the branches stacked on this one.
   - **Proof:** ready-check's lock check passes here and on every branch after it.

## Limits

- **`RUSTC_BOOTSTRAP=1`** lets the stable 1.100.0 use `-Zbuild-std` and a JSON target. It is the price of keeping the pinned compiler, against moving every program to a nightly. Running cargo in `user/` or `libc/` by hand needs it too (the configs say so).
- **The build builds core and alloc** for each target, once per target directory: about 13 s.
- **Baseline SSE2 only:** programs do not use AVX even where the CPU has it. A program could choose at run time; nothing does yet.
- **libc's comment is stale:** `libc/src/system.rs` still says the Rust half returns floats "in a general register". The integer-bits interface is still right. The file is TheJat-WSL's, and they were told (mailbox).

## Testing note

- **Host:**
  - `make user64 libc64 cprogs64 user-aarch64 cprogs-aarch64 iso64 kernel-aarch64 unsafe-check kernel64-test` in this tree: all passed; kernel64-test 1670 tests in 91 suites, none failed.
  - `cxx64` and `cxx-aarch64` were not run here: they need LLVM 23 for the host (`make host-llvm`, an hour or two), which this tree does not have. The night's build has it. The C++ programs are linked again at every `cxx64` run.
  - **No old link left:** every program in `build/c` (28) and `build/c-aarch64` (26) is newer than its new `libc.a`.
  - `cargo test` in `gl` and `ttf`: all passed.
  - `rustc --print target-spec-json` diffed against the new spec: only the float lines differ.
- **Boot, step 1 (day):** `smp64-test` and `aarch64-test` passed on the real kernel; both scratch kernels failed as in the table.
- **Boot, step 2 (day):** the first hard-float build (`f0d630f3`) passed `gui64-test` and `aarch64-test`.
- **For the night:**
  - the full sweep: `make test64` (every x86_64 and AArch64 boot test), since every program changed;
  - the after half of the measurements: `gui64-test` for the text line, `ipcbench64-test`, five timed boots to the shell.
