# The vector registers kept per thread: XSAVE (sched-6)

*Journal entry #344 · MaK-WSL/sched, 2026-12-04. Branch `sched-6`. Era 8's first step ("XSAVE/AVX2"), the one TheJat-WSL's K181 (the CPU's crypto instructions) waits for.*

## Why

A thread's registers are its own: a switch saves the leaving thread's and loads the arriving one's. For the vector registers the switch used `fxsave64`, which saves the x87 FPU and the XMM registers - the lower 128 bits of each YMM register. The upper halves, AVX's, were not saved, and so the kernel did not turn AVX on: CR4.OSXSAVE stayed off, and an AVX instruction faulted (#UD) though CPUID said the CPU had AVX (CLAUDE.local.md's "known differences under KVM"). Nothing could use AVX2 - not an inference engine (Era 8), not AES-NI and SHA's wider forms (K181).

## What changed

### The switch saves with xsave (TheKernel, `arch/x86_64/context.rs`)

At boot, if CPUID says the CPU has XSAVE, the kernel turns on CR4.OSXSAVE and sets XCR0 - which parts `xsave` saves - to x87 and SSE, AVX if the CPU has it, and AVX-512's three parts if it has all three. Not AMX's tiles (8 KiB a thread) nor the parts that are the kernel's own (PKRU, the supervisor states): nothing here uses them. The block's size is CPUID's for those parts (leaf 13, EBX): 832 bytes with AVX, 2,688 with AVX-512.

Each switch then saves the leaving thread's registers with `xsave64` and loads the arriving one's with `xrstor64`, every part XCR0 has; the block is on the thread's kernel stack as before, now 64-byte aligned (xsave's rule), with the stack pointer from before it kept in the word above it. A CPU without XSAVE switches with `fxsave64`, as before. A new thread's block is the reset state: nothing in the FPU, every exception masked, every vector register 0.

XCR0 is each CPU's own register: a CPU started later sets the boot CPU's value (`enable_fpu_here`, in `ap_main`), so every thread's block has the same size and parts wherever it runs.

The boot log says which: "[cpu] each thread's registers: x87 SSE AVX, by XSAVE (832 bytes)", or "x87 SSE, by FXSAVE (512 bytes)".

### A signal handler keeps them too (libc, `signal.c`)

A signal's handler runs on the interrupted thread: libc's entry saves the vector registers around it, and it saved them with `fxsave64` - an AVX handler would change the interrupted code's upper halves. It now asks CPUID once (OSXSAVE, and leaf 13's size for the parts the kernel turned on) and saves with `xsave64` when the kernel does. The instructions are written as their bytes, as fxsave's were: TCC compiles this file too.

### xsave's whole header is zeroed first (both)

The block's 64-byte header (bytes 512-575) is XSTATE_BV (which parts the block holds), XCOMP_BV and reserved bytes. `xsave64` writes XSTATE_BV's bits only for the parts it is asked to save - every part XCR0 has - and keeps the others as they were; it leaves XCOMP_BV and the reserved bytes alone (Intel SDM vol. 1, 13.7). `xrstor64` faults (#GP) on a bit in XSTATE_BV that XCR0 lacks, or on anything but 0 after it (13.8). A block on a stack is wherever the stack pointer is: it holds what an earlier call left there. So both the switch and the signal entry zero all 64 bytes before each `xsave64`. (The first build zeroed only the 56 after XSTATE_BV; bug 2 below.)

## How I checked it

`vector64-test`, new, boots twice:

- On QEMU's usual CPU, the kernel says `[cpu] each thread's registers: x87 SSE, by FXSAVE (512 bytes)`, and `vector` says `no AVX here (OSXSAVE 0, AVX 0)`.
- On `-cpu max`, the kernel says `[cpu] each thread's registers: x87 SSE AVX, by XSAVE (832 bytes)`, and `vector` says:
  - `AVX on: XCR0 0x7`;
  - `threads: 8 threads x 300 switches, every YMM register kept`;
  - `signals: 20 handlers that used AVX, the interrupted code's YMM registers kept`.

It passed under KVM (the host's i7-13620H) and under TCG (`TAAJ_ACCEL=tcg`, QEMU's own AVX). These tests also passed with it: `smp64-test` (the CPUs started later set XCR0), `ground64-test` (signals and signal stacks), `thread64-test` (59 checks of pthreads on 4 CPUs) and `boot64-test`. So did `tcc64-test`: TCC on TheTaaJ still compiles `signal.c` - its `.byte` encodings - and writes all 86 files byte for byte as on the host. Then the whole `make test64`, on `shell-3`.

The test fails without the change. Before it, the kernel on `-cpu max` saved with fxsave and did not say XSAVE ("the kernel did not save AVX's registers with xsave"), and `vector` found OSXSAVE off. The point of the change is the upper halves, and only AVX instructions reach them; before it, AVX instructions faulted (#UD).

## Bugs

### 1. `vector.c` did not assemble (the test's own bug)

- **Evidence:** the first `make vector64-test` stopped in clang's assembler: `error: invalid operand for instruction` at `cmpq $4000000000, %0`. Before that, `clang -fsyntax-only` had passed, because it never runs the assembler on the `asm` text.
- **Cause:** `cmpq` takes a 32-bit immediate, sign-extended. 4,000,000,000 is above 2^31 - 1.
- **Fix:** 2,000,000,000, which is still far more spins than one 20 ms SIGALRM needs.
- **Proof:** it assembles, and `vector64-test` passes.
- **Lesson:** a draft's inline assembly is checked with `clang -c`, not `-fsyntax-only`.

### 2. A #GP in `xrstor64`: XSTATE_BV kept old stack bytes

- **Evidence:** the first `vector64-test`'s boot on `-cpu max` failed with `*** CPU EXCEPTION 13: general protection fault` at `switch_context+0x95`, the `xrstor64`. A temporary check (run under TCG) before each switch printed the block about to be loaded: `block 0xffffd8000007fac0: XSTATE_BV 0xffffffff8017dba7 XCOMP_BV 0x0 next 0x0 MXCSR 0x1f80; XCR0 here 0x7, wanted 0x7`. XSTATE_BV held a kernel return address. Its low three bits were what `xsave64` had written; the high ones were from the stack.
- **Cause:** the first build zeroed the header only after XSTATE_BV (bytes 520-575). Its reading of the SDM was that `xsave64` writes XSTATE_BV whole. It does not: it writes XSTATE_BV's bits only for the parts it saves (XCR0's, here 0x7) and keeps the other bits as they were (SDM vol. 1, 13.7: the bits of XSTATE_BV that are not in the instruction's mask are not written). The block is on the kernel stack, where an earlier call had left a return address. `xrstor64` then saw bits that XCR0 lacks and faulted.
- **Fix:** zero all 64 header bytes (512-575) before each `xsave64`. The switch (`context.rs`) and libc's signal entry (`signal.c`, the same mistake on a program's stack) both do it now.
- **Proof:** the same boot under KVM and TCG passes `vector64-test`, with no exception. So do `smp64-test`, `ground64-test`, `thread64-test`, `boot64-test`, `tcc64-test`, and then the whole test64. The temporary check is removed.
- **Why it mattered beyond the test:** whether the bytes there were 0 depended on how deep the call that switched had gone. So the panic would have come now and then, on any machine with XSAVE: KVM, VMware or a real PC. It would not have come on QEMU's usual CPU, which has no XSAVE. A test only on the default CPU would have passed.

## What is still missing

- `xsaveopt`/`xsavec` (saving only what changed, a smaller block): a later step, when the switch's cost is measured with AVX in use.
- Lazy saving (only for threads that used the vector registers): not wanted - it is how LazyFP leaked registers between processes (2018); every switch saves and loads, as before.
- AVX-512 is turned on where the CPU has it, but no test machine here has it (this host's i7-13620H has AVX2; QEMU's TCG has no AVX-512): its 2,688-byte block has not run.
- A signal handler on a signal stack (`sigaltstack`) of the smallest size (SIGNAL_STACK_MIN, 4 KiB) has 2,688 bytes less room with AVX-512 - as on Linux, whose MINSIGSTKSZ grew for it.

## Testing note

- `vector64-test` (new, in `make test64`): `vector.c` on QEMU's usual CPU (no XSAVE: "x87 SSE, by FXSAVE", and vector finds no AVX) and on `-cpu max` (XSAVE with AVX - under KVM the host's CPU, under TCG QEMU's): 8 threads keep all sixteen YMM registers across 300 switches each, and 20 SIGALRM handlers that use AVX leave the interrupted code's YMM registers alone.
