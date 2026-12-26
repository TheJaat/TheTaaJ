# Each thread's vector registers in a block of its own, saved by XSAVEOPT (k254-fpu-1, K254)

*Journal entry #NNN · MaK-WSL, 2026-12-24. On `night-r5-1` (unmerged); the kernel at k254-fpu-1 (5264c5be). Kernel and docs; no system call added, no change to `sched.rs`.*

## Why

K254, a faster thread switch (333-515 ns here against Linux's 84-106, 2026-12-09). Its row asks first for "save the floating-point and vector state only for threads that used it since (lazily, or by XSAVEOPT's own tracking)". What was done before:

- sched-6 (entry 344): XSAVE, AVX and AVX-512 kept per thread.
- sched-15 (entry 363): `xsavec64` - the init optimization, nothing written for a part in its initial state. XSAVEOPT was rejected **only because the block was on the kernel stack**: its modified optimization skips a part unchanged since the last XRSTOR *from the same address*, and a stack is reused between a switch in and the next switch out.
- sched-16 (entry 364): a kernel thread's registers neither saved nor loaded; night-b2 (entry 464): except `spawn_fp`'s.
- sched-31/32/34: the switch's other bookkeeping.

Searched before starting: `git log --all --grep=K254`, `grep -rl -i xsave docs/journal`; no branch had moved the block off the stack or used XSAVEOPT.

## Design

The lazy way (CR0.TS / CPACR_EL1 traps, an owner per CPU) stays rejected (chapter 3's "Why": LazyFP). XSAVEOPT's own tracking needs no trap and never leaves one program's registers for another: the arriving thread's are still loaded whole at every switch. It only needs the block to be at **one address for the thread's whole life, written by nobody but the save**. So:

- **x86_64: the block moves from the switch frame into the thread's record** (`context::FpArea`, a heap block of `AREA` bytes, 64-byte aligned, like RISC-V's `FpArea`). It is made once, with the reset state (`kernel64::xstate::init_block`, host-tested), freed with the record.
- **Only threads that `keeps_fp` get one**: `FpArea::new(process.is_some())` in `Thread::new`, and `FpArea::new(true)` in `spawn_thread` for a `spawn_fp` kernel thread, before it is queued. A kernel thread has none, so nothing is saved or loaded for it - sched-16's rule, the same threads (a thread's process never changes).
- **The save and the load** are `fp_leave` and `fp_enter`, called by the scheduler where RISC-V's already were (threads.rs; interrupts off; `fp_leave` before the next thread's `leaving` spin, `fp_enter` after it). `switch_context` is now just the six registers and the stack pointer; `initial_stack` writes no block. AArch64 still saves q0-q31 in its frame (it reads `skip`; x86_64 ignores it).
- **The instruction** (`kernel64::xstate::how`): XSAVEOPT where CPUID 0xD,1:EAX bit 0 says so (the standard layout, the init and the modified optimizations), else XSAVEC, else XSAVE, else FXSAVE. `XSAVE` (the byte) gains 3 for XSAVEOPT; the boot log says `by XSAVEOPT (N bytes)`; `vector-test.sh` accepts it.
- **The header is no longer zeroed at each save.** It was, because a stack holds old bytes (sched-6's bug 2, sched-15's bug 1). The block now is written whole once by `init_block`, and no save instruction writes the reserved bytes (XSAVE and XSAVEOPT write XSTATE_BV's bits of XCR0's parts only, XSAVEC XSTATE_BV and XCOMP_BV), so they stay 0. Eight stores fewer per save.
- **Not XSAVES** (XSAVEOPT's tracking with the compacted form): it needs XRSTORS and IA32_XSS; for later, measured.

What a switch writes now, for a thread that ran in user mode with only its general registers since it arrived (most threads between two waits): XSTATE_BV, and none of x87, SSE or AVX. Before: x87 and SSE (416 bytes of the legacy area) always, and the header.

## Every reader and writer of a thread's saved FP state, and why each stays right

XSAVEOPT may leave a part unwritten when (SDM vol. 1, 13.6) the last XRSTOR on this CPU was from this address, at this privilege level, in the same VMX mode, and the part was not modified since. It is right exactly when the block still holds what that XRSTOR loaded. So every access to a block:

1. **`FpArea::new`** (x86_64 context.rs) writes it whole, before the thread is in the table - no CPU can run it yet.
2. **`fp_enter`** reads it (`xrstor64`, or `fxrstor64` without XSAVE) on the CPU the thread arrives on, interrupts off, after rule 1's spin (its last CPU has finished `fp_leave`, Release/Acquire through the `leaving` flag). This XRSTOR is what the CPU's tracking starts from.
3. **`fp_leave`** writes it on the same CPU when the thread leaves. Between 2 and 3 the thread runs on that one CPU and nothing writes its block:
   - **The kernel** has no FP or SIMD code (soft-float targets); interrupts, faults, NMIs and system calls do not touch the registers or the block.
   - **Signals**: the kernel's signal frame (`abi::signal::Context`) holds the general registers only; libc's trampoline saves and restores the FP registers itself, in user memory (signals.rs's header). No kernel access to the block.
   - **The debugger** (gdbstub, `debug.rs`): reads and writes the general registers and memory, never the FP block (`grep -i 'xmm\|fpu\|float' src/gdbstub* src/debug.rs`: nothing).
   - **Hibernation** (`arch/x86_64/hibernate.rs`): saves the running thread's registers on *its own stack* with `xsave64` (not `xsaveopt64`: that block is stack), and loads them back from there at the wake. That load is from another address, so the hibernating thread's next `fp_leave` finds the tracking not matching and writes every part in use. Every other thread's block was written whole enough at its last `fp_leave` (it holds the thread's state, skipped parts included) and is in the image as memory.
   - **S3** (`suspend.rs`): the CPU is reset (INIT/RESET clears the tracking); its registers come back from the suspend path's own stack block - again another address.
   - **EFI runtime calls** (`efi.rs`): `fxsave64`/`fxrstor64` around the firmware, on the calling thread's stack. They leave x87 and SSE as they were. FXRSTOR is not XRSTOR: it does not move the tracking's address, but any part the firmware or FXRSTOR changed is marked modified, so XSAVEOPT writes it - the values the registers hold, which are the thread's. (AVX's upper halves across a firmware call are as before this change: not kept by fxsave.)
   - **The FP self-test** (`selftest/fpu.rs`): its `spawn_fp` threads have blocks and are switched like a program's.
4. **Migration**: a thread that leaves CPU A and arrives on CPU B is loaded on B (`fp_enter`) before it runs there, so B's tracking points at the block from then on. A's tracking may still name the block, but A saves to it only after the thread arrives on A again, which loads it again first. No CPU saves into a block it did not load since.
5. **A freed block's address reused**: a block is freed only with its record, after the thread's last switch (rule 4). A new thread's block at the same address is written whole by `new`, and the new thread's first save on any CPU follows its own first load there.
6. **Under a hypervisor** (KVM, Hyper-V): the tracking includes the VMX mode, and a host that switches the guest's FP state does so with its own XRSTOR(S) from its own buffer, which does not match the guest's address - at worst a full save. This is what Linux relies on as well (it saves with XSAVEOPT or XSAVES into a fixed per-task buffer).
7. **`Drop`** frees it; nothing reads it after.
8. **AArch64** is unchanged: its save is in its frame and not optimized (`switch_round_trip` passes 0).

## Bugs

None found in this change (a compile error, in Tests, does not count). The host test's mutations (below) each fail as they should; one of them (no zeroing of the new block) crashes the test with SIGSEGV - XRSTOR's #GP on stale reserved bytes - which is why `init_block` writes every byte and why the per-save zeroing could go only with a block of the thread's own.

## Tests (only what was run, on MaK-WSL, during a full test: every command capped, `CPUQuota=100%`, `nice 19`, `-j 1`)

- **New and changed host tests in `kernel64::xstate`:**
  - `the_cpu_decides_the_instruction_and_the_parts`: XSAVEOPT first, alone enough; XSAVEC without it; XSAVE with neither; FXSAVE without XSAVE whatever sub-leaf 1 says.
  - `block_sizes_and_new_threads_headers`: XSAVEOPT's block is the standard size; its header the standard form's.
  - `a_new_threads_block_is_the_reset_state` (new): stale 0xAA bytes, then FCW 0x037F, MXCSR 0x1F80, XSTATE_BV x87|SSE, XCOMP_BV 0 (or compacted for XSAVEC), every other byte 0; FXSAVE's 512 only.
  - `xsaveopt_round_trip_on_the_host` (new): the host's own `xsaveopt64`/`xrstor64` on a block made by `init_block`, at one address throughout: saved-clobbered-loaded; changed after a load (must be written); unchanged after a load (may be skipped, still given back); the reserved bytes still 0. Here: standard size 832 bytes for XCR0 0x7.
- **Mutations, by hand, each caught:** XSAVEC chosen before XSAVEOPT (fails the choice test); XSAVEOPT's size the compacted one (fails the sizes test); MXCSR not written (fails the reset test); the block not zeroed first (reset test fails, round trip dies of SIGSEGV); XSAVEOPT's header compacted (three tests fail).
- `cargo test --lib --target x86_64-unknown-linux-gnu` (kernel64): 764 passed, 3 ignored.
- `make user64` then `make kernel64` (x86_64): built, no warnings. `llvm-objdump` shows `switch_context` as six pushes, two moves, six pops and `ret`, and `xsaveopt64`/`xsavec64`/`fxsave64`/`xrstor64`/`fxrstor64` on one register (the record's block) in the scheduler.
- `make kernel-aarch64`: built, no warnings.
- `cargo clippy --release` (x86_64): no warning on a changed line (two doc-list warnings of mine in `xstate.rs` fixed). The tree's six old clippy errors (`mm.rs`'s `AHEAD`, `tlb.rs`'s empty range) are not this change's.
- Not checked: RISC-V and LoongArch (this machine's default toolchain has no `core` for them); their change is `FpArea::new`, returning what `default` did.
- One compile error of mine on the way (`process` moved into the record before `FpArea::new(process.is_some())` read it), fixed before any test.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | Per switch of a program thread: the header's eight stores gone; with XSAVEOPT nothing written for x87, SSE or AVX unless the thread changed them since it arrived. Not yet measured in a boot (below) |
| Safe | Not lazy: every arriving program thread is loaded whole; every reader and writer of the block listed above |
| Microkernel | No new call, no policy; the switch does less |
| Portable | x86_64 only; AArch64, RISC-V, LoongArch get `FpArea::new`, which changes nothing there |

## What is still missing

- **The boot tests and the measure** (not run here: a full test was running, and boots were not allowed) - run in k254-fpu-2 (journal NNN-k254-fpu-2): the boot tests passed, a new stress (`vector`'s mixed phase) kept every thread's registers, and the plain switch on a CPU with XSAVEOPT measured ~8% faster.
- **XSAVES** (the compacted form with the same tracking): needs XRSTORS; measured first.
- **AArch64**: no hardware tracking; a trap-based lazy save is LazyFP's design, not wanted.
- Memory: a program thread's block is now on the heap (AREA, 512 bytes to 2.7 KiB with AVX-512) rather than transient on its kernel stack.

## Testing note

**Boot tests that must run before a merge** (`kernel/kernel64/scripts`):
- `vector64-test` (`vector-test.sh`): `by FXSAVE` on QEMU's usual CPU; on `-cpu max` (under KVM) now `by XSAVEOPT`, and its 8 threads x 300 switches keep every YMM register, its 20 AVX signal handlers leave the interrupted code's alone.
- `boot64-test` and `boot64-uefi-test` (`check-boot.sh`): the FP self-test (`[selftest] fpu: ...`, `spawn_fp` threads) and `cfloat`'s four copies "0 wrong".
- `thread64-test` (`thread-test.sh`), `smp64-test`, `gdb64-test` (`gdb-test.sh`: the stub reads registers; no FP), `suspend64-test` and `hibernate64-test` (the resume path's own block), `aarch64-test` and `aarch64-thread-test` (AArch64 unchanged; `FpArea::new` compiles to nothing).
- **The measure:** `schedbench64-test` (`schedbench-test.sh`), its yield, handoff and wake lines on 1, 2 and 4 CPUs under `TAAJ_CPU=host`, against `night-r5-1`'s on the same night - the yield's ns a switch is K254's number.
