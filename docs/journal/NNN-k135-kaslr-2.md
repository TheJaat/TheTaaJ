# The kernel runs where the loader moved it, and the UEFI loader can move it (k135-kaslr-2)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-15. On `k135-kaslr-1` (journal `NNN-k135-kaslr-1`). K135's second step toward a kernel at a random virtual address. The user's yes of 2026-12-15: "push it when tests pass and start the kernel step".*

## Why

`k135-kaslr-1` linked the x86 kernel position-independent, and made the UEFI loader apply its 2,080 relocations, for a move of 0. This step makes the move real, behind an option:
- the kernel accepts running at another virtual address, and everything that compares an address with the linked ones takes the move off first;
- the UEFI loader moves the kernel there when the command line says `slide=random`.

The last step makes the move the default.

## What changed

### The kernel (TheKernel)

- **`arch/x86_64/mmu.rs`, `set_image_place`:** the boot info's `KernelVirtual` may now be up from the linked `0xffffffff80100000` by whole 2 MiB pages, less than 1 GiB, as the physical place already could be.
  - Before, any virtual address other than the linked one, plus the physical move, was refused.
  - The two moves are checked separately, each with its own message.
  - The move is kept as `IMAGE_SLIDE`; `image_slide()` gives it.
  - `kernel_physical` was already `virtual - delta`, with the delta from the boot info, so the kernel's own page tables (`map_kernel`), the user-entry pages and the AP start page were right without a change.
  - `image_moved()` (the physical move) now adds the slide back, so it means what it did. Bug 1 is here.
- **`backtrace.rs`:** the symbol table holds linked addresses, so each lookup (the faulting instruction, each return address, AArch64's link register) takes the slide off first. Proved by bug 1's own panic, which named every function at the moved addresses.
- **`gdbstub.rs`:** answers `qOffsets` with `Text=…;Data=…;Bss=…`, all the slide, so gdb, which reads the symbols from the linked file, adds the move to every one. The move is passed in `gdbstub::IMAGE_SLIDE`, set by `set_image_place` before gdb can attach. Host tests: the packet's answer (0 here), and `offsets()` for 1 GiB and 2 MiB.
- **`main.rs`:** the boot report says `running N MiB up from its linked addresses (K135)` when moved.
- AArch64, RISC-V and LoongArch get an `image_slide()` of 0, for the shared backtrace. Their loaders never move the kernel virtually.
- Nothing else in the x86 kernel uses `KERNEL_WINDOW` as "where my code is". The heap, the stacks, MMIO and the direct map are all below the top 2 GiB, so the image moved inside them meets nothing.

### The UEFI loader (TheBootloader)

- `slide=random` on the command line: `g_Slide` is one of the 2 MiB steps up that keep all of the image inside the window's gigabyte, `1 + Entropy() % Slides` of them, never 0. An `ET_EXEC` kernel is never moved.
- The relocations are applied for it (refused before any word is written, as before).
- The window is mapped for it: `KERNEL_WINDOW + g_Slide + x` maps to `x + g_Moved`, with nothing below `g_Slide`.
- `KernelVirtual` and the entry point are moved by it.
- The kernel's line says `N relocations applied (virtual M MiB up)` instead of `checked`.

## Bugs

1. **`image_moved()` overflowed when the virtual move was bigger than the physical one** (found by the first boot with `slide=random`).
   - Evidence: `kernel 12160 KiB at 0x29900000 (moved 664 MiB up), 2083 relocations applied (virtual 834 MiB up)`, then `*** KERNEL PANIC: panicked at src/arch/x86_64/mmu.rs:205:5` … `panic_const_sub_overflow` … `kernel64::kernel_main+0x2ba8`.
   - Cause: I wrote `KERNEL_WINDOW - delta + slide`. With delta = `virtual - physical`, `KERNEL_WINDOW - delta` is `moved - slide`, below 0 when the slide is the bigger move.
   - Fix: wrapping arithmetic, with a comment.
   - Proof: the next boot (`moved 386 MiB up` physically, `366 MiB up` virtually) passed every self-test and got to idle with the services up, and both CPUs ran.
   - The panic itself was useful evidence: a kernel running 834 MiB from its linked addresses printed a backtrace with every name right, so the symbol lookup takes the slide off as it should.

## The test

`uefi-place-test.sh` (`uefi-place64-test`) gains a menu entry `Moved` (`place=random slide=random`) and boots 5-7:
- each must say `running N MiB up from its linked addresses (K135)`, the loader `relocations applied (virtual N MiB up)`, and a virtual address not the linked one;
- each must pass everything boots 2-4 do: idle, the kernel's frames found where they were put, the image mapped as built (code RX, data NX), the memory self-test, no panic;
- the three must not all be at one address.

Boot 1, with no option, must now run at `0xffffffff80100000` and not say it was moved.

## How I checked it

2026-12-15, x86_64 under KVM:

| | |
|---|---|
| kernel `cargo test --lib` | **641 passed** (the stub's 6 with `qOffsets`) |
| first `slide=random` boot | bug 1 |
| second | idle, all self-tests, both CPUs, network up; `moved 386 MiB up`, `running 366 MiB up` |
| `stage2-test` | **passed** (431 checks) |
| `uefi-place64-test` | **passed**, 52 s: boot 1 at its linked addresses; place=random at 0x18900000, 0x26700000, 0xb700000; **slide=random running at 0xffffffffa9100000, 0xffffffff87300000, 0xffffffffa8900000**, each through every check |
| `boot64-uefi-test` | **passed**, 580 s (not moved: the default) |
| `boot64-test` (BIOS) | **passed**, 572 s |
| `gdb64-test` | **passed**, 20 s |
| `aarch64-test` | **passed**, 149 s (its `image_slide()` of 0) |

## Not done

- **The move is not the default:** the last step makes `slide=random` the UEFI loader's default (with a way to turn it off for debugging), so `boot64-uefi-test` and every UEFI boot run moved.
- **The BIOS loader and AArch64** still run the kernel at its linked addresses.
- **gdb with a moved kernel:** the stub answers `qOffsets` (host-tested), but `gdb64-test` boots the BIOS way, unmoved. A moved gdb boot comes with the default.

## Testing note

- Automated: as in "The test" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
