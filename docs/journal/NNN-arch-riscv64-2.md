# RISC-V 64: the other harts (arch-riscv64-2)

*Journal entry #NNN · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10. K169's step 8 of the port contract, on top of `arch-riscv64` (not yet merged). The night of 2026-12-10 was development only (the user): nothing here was booted. What can only be known by booting is under Risks, and the boots are listed in the Testing note.*

## What was missing

`arch-riscv64` (2026-12-08) took RISC-V through the port contract's steps 1-5 on one hart. Its `smp.rs` counted the harts the tree lists and said it ran on the boot hart only; `poke`, `stop_others`, the TLB shootdown and `fence.i` reached only the hart that ran them, which was correct only because there was one. The journal's "What is left" named step 8: the SBI's HSM, an entry per hart, remote fences for the TLB and `fence.i`.

## What was done

**The parts that are only arithmetic and agreement, on the host** - `kernel64::riscv64::harts` (new, 7 tests):

- `result`: the SBI's standard errors (0 success, -1 failed ... -8 already stopped) as a `Result`.
- `State`: HSM's HART_GET_STATUS answers, and `startable` - only a *stopped* hart is the kernel's to start.
- `plan(listed, boot, max)`: which harts to start, in the tree's order, each once, up to the kernel's `MAX_CPUS`; and the boot hart's *place* in the tree's list. The boot hart is known by the id the firmware passed in a0, not by being listed first - OpenSBI picks its boot hart by lottery (bug 1).
- `windows(harts, each)`: the harts named in the SBI's form, a 64-bit mask and a base (bit n means hart base+n), one call per window of 64 ids that holds any - any order, repeats allowed, no overflow at the top of the id range. Tested against every hart of a spread-out set being named exactly once.
- `Handshake`: AArch64's STARTING / ARRIVED / AWAKE / ABANDONED states as a type: the started hart and the boot hart each move it by compare-and-exchange, so exactly one wins - a hart given up on stops before touching anything shared, and a boot hart giving up in the very moment the hart answered sees the answer. Tested in each order, and raced from two threads 2000 times: the boot hart counted the hart exactly when the hart went on.

**The kernel's half** (`arch/riscv64/`):

- `sbi.rs`: calls with five arguments (`call5`; the remote `sfence.vma` takes four), HART_START returning a `Result`, HART_GET_STATUS, the RFENCE extension's `fence.i` and `sfence.vma`.
- `smp.rs`, `start`: checks the firmware has HSM, IPI and RFENCE (without the last two a started hart could not be poked or told of a changed mapping, so none is started); then for each hart of the plan: asks its state, takes its PLIC context from the tree, gives it a stack, fills `START` (the kernel's `satp`, the stack top, its number), and asks HSM to start it at `secondary_start`'s physical address. One hart at a time, each waited for up to 5 s per state, as AArch64 does; a hart that does not answer stops the starting of the rest (it may still come late and read `START`). Then the same "counting together" proof as on the PC and AArch64: 100,000 additions per hart, with a lock and without.
- `entry.rs`, `secondary_start`: the hart arrives with the MMU off at a physical address. The boot tables (`boot_root`) are still in the image and still map it both where it is and where it was linked, so they turn its MMU on exactly as for the boot hart; it jumps high, then changes to the kernel's own tables (`START`'s `satp`), takes its stack and its number (`tp`), and calls `secondary_main`. `START`'s field offsets are given to the assembly by `offset_of!`, not written out.
- `secondary_main`: the handshake's ARRIVED first, then the trap entry (`stvec`), its PLIC context (every line off, threshold 0), the software and external interrupt bits, AWAKE; counts; waits for `release`; starts its own timer; runs its idle thread.
- `plic.rs`: a context per CPU instead of one. Device lines are let in on CPU 0's context only - every device interrupt is taken by the boot hart, as the first SMP step of each architecture did; spreading them needs a line's enable bit moved between contexts.
- `poke`: the SBI's `send_ipi` to the harts of the CPU set, by `windows`. `stop_others`: sets `STOPPING`, then the same interrupt; the software interrupt handler halts when it is set (RISC-V has one software interrupt, AArch64 has an SGI per meaning).
- **Fences on the other harts**: `sfence.vma` and `fence.i` reach only the hart that runs them (AArch64's `tlbi ...is` and cache maintenance are broadcast; RISC-V's are not). `mmu::forget_everywhere(start, end)` fences this hart (a page at a time up to 64 pages, else all) and the others through RFENCE, which returns once each has; `tlb::kernel_unmapped` and `tlb::shootdown` now use it on RISC-V (they were AArch64's empty broadcast versions). `commit_mappings` and `code_written` fence the others too. All of them do nothing extra while no other hart runs.
- `riscv64-test.sh`: `smp2` now checks "2 harts awake", the counting (200,000 of 200,000 with a lock) and "2 harts run threads"; a new `smp4` the same with four - where the lottery can make the boot hart any of the four.

## Bugs

1. **The boot hart's PLIC context was taken as the first listed hart's.** `plic::init` used `plic.context(0)`: the context of the hart at place 0 in the tree's list, assumed to be the boot hart. OpenSBI chooses its boot hart by lottery among the harts that reach it (on QEMU's `virt` with `-smp 2` or more, any of them can win), and passes its id in a0, which `kernel_main` received as `hart` and only printed. *Evidence*: reading `plic.rs`, `boot_riscv64.rs` and the tree reader (`Plic::contexts` is by place in `Machine::cpus`). *Effect*: none seen - on one hart there is no other place, and no RISC-V driver enables a device line yet - but with a boot hart other than hart 0, every device line would have been enabled on another hart's context, and its interrupts would never have come to the hart that claims them. *Fix*: `smp::set_boot_hart(hart)` first thing in `kernel_main`; `smp::boot_place` finds its place, used by `plic::init`, by the tree report, and by `harts::plan`. *Proof*: host test `the_boot_hart_wherever_it_is_listed` (the plan and the place for a boot hart listed third, listed out of order, and not listed); the boot proof is `smp4` (Testing note).

## Risks (known only by booting)

- **The boot tables are still whole when a hart starts.** `secondary_start` relies on `boot_root` and its tables still mapping the image at its physical and its linked address after `mm::init` has moved the boot hart to the kernel's own tables. They are in the image's `.bss`, which `mm::init` keeps out of the allocator (the image's text-to-data range), and nothing writes them after `map_early_device` stops; but no boot has proved it.
- **OpenSBI's remote fences with the caller's interrupts off.** `forget_everywhere` may be called with an IrqLock held. RFENCE is carried by machine-mode interrupts, which supervisor mode's masking does not stop, so the other harts answer; QEMU and OpenSBI 1.x do so, by the specification - unproven here.
- **The cost of `commit_mappings`.** It now traps to the firmware and interrupts every other hart each time a kernel mapping is added (mm.rs: devices, stacks, the heap's growth). Rare today; if the boot shows it slow, fencing only the range would do (the SBI takes a range).
- **One overflow stack for all harts.** `traps.rs`'s stack for a stack that ran out is one, in the image. Two harts overflowing at the same moment would share it - a fatal path only, printed and halted, but the second report could be garbled.
- **The shared self-tests on several harts.** `selftest::wakeups` and `selftest::pressure` now run after `release`, with the other harts taking threads. They were written for several CPUs (they run so on the PC and AArch64), but not yet on RISC-V's.
- **The lottery itself.** Whether QEMU's `virt` with OpenSBI ever picks a hart other than 0 is up to the host's timing; `smp4` passes whichever it picks, and its log says which (`[cpu] hart N`).

## What is left

- Device lines spread over the harts (each line enabled on one chosen context, moved when asked), and device messages (an IMSIC, the AIA).
- Step 6, programs - still the next step of the port (journal `arch-riscv64`).
- ASIDs, then shootdowns aimed only at the harts that ran the tables (today every running hart is fenced; without ASIDs they forget everything at a switch anyway).
- Sharing the start handshake with AArch64 (`harts::Handshake` is AArch64's states as a type; its smp.rs still has them inline).

## Testing note

Run tonight (development only, no boots):

- `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu riscv64`: 11 passed (the 7 new `riscv64::harts` tests and the 4 of `riscv64`); the whole library: 345 passed.
- `make kernel-riscv64`: builds, no warnings. The disassembly of `secondary_start` checked by hand: `boot_root`'s address by `auipc`, the Sv48 mode bits, the jump through the literal, `START`'s fields at 0, 8, 16.
- `tools/unsafe-check.sh`'s lints on the RISC-V kernel (`cargo clippy --target riscv64imac-unknown-none-elf`, `undocumented_unsafe_blocks` and `missing_safety_doc` as errors): clean.
- `cargo check --release` for `aarch64-unknown-none-softfloat` and `x86_64-unknown-none` (tlb.rs's cases were split): clean.

For the night test, the boots (`make riscv64-test`, under the test lock):

- `riscv64-test: plain passed`, `sbi-timer passed` - one hart, as before ("1 hart: no others to start").
- `riscv64-test: smp2 passed` - "[smp] 2 harts awake: CPU 1 (hart N) started by the firmware (the SBI's HSM)", "[smp] counting together: 2 harts reached 200000 of 200000 with a lock", "[smp] 2 harts run threads".
- `riscv64-test: smp4 passed` - the same with 4 (400000).
- the five `fault-... passed`, then `riscv64-test: all passed`.
