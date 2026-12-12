# A kernel thread's vector registers neither saved nor loaded at a switch (sched-16, K254)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-10. On `sched-15`: merge after it. Taken while TheJat-WSL's answers on shlib-9 were pending (the coordinator: a sched item touching only my files).*

## Why

K254 wants a faster thread switch: 333-515 ns here, against Linux's 84-106 (2026-12-09). sched-15 measured a save and a load of the vector registers at 43-82 ns a round, and its "Not done" named the next step: a kernel thread never needs them saved.

The idle thread is a kernel thread. A CPU that idles between two program threads used to switch program → idle → program, which means two saves and two loads; one of each was idle's own, which holds nothing.

Earlier work, from searching every branch: sched-6 (XSAVE), sched-15 (XSAVEC); none on this.

## What was done

- `switch_context` takes a third argument, `skip` (`arch::SKIP_SAVE` = 1, `arch::SKIP_LOAD` = 2):
  - **x86_64:** with SKIP_SAVE it jumps past the header's zeroing and `xsave64`/`xsavec64`/`fxsave64`; with SKIP_LOAD past `xrstor64`/`fxrstor64`. `skip` is kept in r8, because `xsave64` takes edx.
  - **AArch64:** the same for the `stp`/`ldp` of q0-q31 and FPCR/FPSR (`tbnz x2`).
  - **The frame keeps its layout either way.** The block is still reserved and the stack pointer is still stored above it, so `initial_stack` is unchanged, and a thread's frame is read the same way whichever kind of thread left it.
- The scheduler (`threads.rs`, at the switch) sets SKIP_SAVE when the leaving thread has no process and SKIP_LOAD when the arriving one has none. A thread's process never changes after it is made, so a thread is a kernel thread for its whole life. Only threads made with a process (`spawn_in(Some(..))`: `start_process` and `create_thread`) ever enter user mode.
- `switch_round_trip` (AArch64's check of the switch itself) passes 0: both its contexts have FP registers.

**Why it is safe:**
- The kernel's targets have no FP or SIMD instructions; `context` alone uses them. So a kernel thread never reads or changes these registers.
- While it runs, they hold the last program thread's values. That thread's own copy was saved when it left, so nothing is lost. The next program thread to arrive gets its own loaded whole: `xrstor64` sets every part, the ones in their initial state included.
- **This is not lazy saving.** There is no trap and no owner per CPU, and a program never runs with another program's registers. LazyFP's leak needs exactly that.

## Bugs

None found.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | One save and one load fewer for each visit of a kernel thread: about 43-82 ns each round on this host (sched-15's measure). To be measured at night with schedbench's switch and wake numbers |
| Safe | A program thread's registers are always loaded whole when it arrives; kernel threads never use them (soft-float targets). Not lazy (no trap, no state left for a program) |
| Microkernel | Nothing new: the switch only does less |
| Portable | Both CPUs, the same rule (`arch::SKIP_SAVE`, `arch::SKIP_LOAD`) |

## Not done

- **A thread that uses its registers rarely** (most program threads in a wait) is still saved and loaded each time. Telling them apart needs XSAVEOPT's tracking, which a block on the stack defeats (sched-15), or a trap, which is lazy saving. Not planned.
- **A note for J57 (exec, Track B):** if exec ever moves a thread into another process, or makes a kernel thread a program's, this rule must follow: the skip is decided from `process` at each switch.

## Testing note

Host, in the day:
- `cargo check --release` of kernel64, x86_64 and AArch64: clean.
- `cargo test --lib` (kernel64, the host): 336 passed, 1 ignored (the switch itself is in the kernel binary, not the library: its checks are the boot tests below).

**Boot tests for the night:**
- `boot64-test` and `aarch64-boot-test`: `cfloat`'s four copies, 30,000,000 rounds each with "0 wrong", preempted onto CPUs that idle between them. This is the check that a program's registers survive switches through kernel threads;
- `vector64-test` (sched-15's: AVX values kept across switches, under KVM's `-cpu host`), `thread64-test`, `smp64-test` and `aarch64-smp-test` (AArch64's `switch_round_trip` among the self-tests);
- `schedbench64-test`: the switch and wake times, before (`sched-15`) and after, for this journal.
