# K135 in the BIOS loader: a BIOS boot runs the kernel at a random place too (k135-bios-1)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-16. On `chooser-session-1` (the night's stack, which is on `k135-kaslr-3`). The night's list, item 8. The user's standing order for the night: develop, test each branch, push, no merges.*

## What was missing

K135's three steps (k135-kaslr-1 to -3) made the kernel position-independent, and the **UEFI** loader runs it at a random 2 MiB step up in the window on every boot. The **BIOS** loader (stage 2) still ran it at its linked addresses. A machine booted by BIOS (every BIOS test, and older PCs) had a kernel whose every address was known in advance. That is what K135 was for.

## What changed (TheBootloader)

- **`stage2/elf.c`:**
  - The `PT_DYNAMIC` header is kept in the first pass, so the relocations can be found.
  - After the segments are loaded, an ET_DYN kernel that is all in the window gets a slide: `1 + entropy() % Slides` steps of 2 MiB, where `Slides` is the number of steps that keep all of it in the window's gigabyte. The slide is never 0.
  - `entropy()` is the UEFI loader's (RDTSC, plus RDRAND where the CPU has it, through splitmix64's finish), cut to 32 bits.
  - Its relocations are applied by **the UEFI loader's own `relocate.h`**, the code its host tests already cover: one place for that logic, not two.
    - They are checked with no slide too, on every boot: each word must hold its linked address, or the kernel is refused before it runs.
    - Nothing is written unless every entry is good. Two `PT_DYNAMIC` headers are refused.
  - The entry and `g_kernelVirtual` (the boot info's KernelVirtual) move with the slide. The bytes stay where they were loaded (`g_kernelMoved`, the physical move, is separate and unchanged).
  - An ET_EXEC kernel, or one with identity-mapped segments, is never slid.
  - It prints `Its addresses moved up (K135), MiB: 0x...`.
- **`stage2/longmode.c`:** the window maps `KERNEL_WINDOW + slide + x` to physical `x + moved`. **Below the slide nothing is mapped**, as in the UEFI loader's window, so an address left unrelocated faults at once instead of quietly reading other bytes.
- **`uefi/relocate.h`:** a guard (`RELOCATE_HAVE_ELF64`) so stage 2 can include it with its own `Elf64_Phdr` (the same fields).
- **Stage 2 has no 64-bit division** (32-bit freestanding, no compiler runtime), so the two divisions by 2 MiB are shifts (`>> 21`). The step count is below 512, so its modulo is 32-bit.

**No command line, so no `noslide`, on BIOS.** The BIOS loader has no line a person types; its only "command line" is the `slot=` it makes from `boot.state`. A debugging boot at the linked addresses goes through the UEFI menu's `noslide`. gdb follows a slide anyway (the stub's qOffsets, k135-kaslr-2), and backtraces take it off (`image_slide`).

The kernel needed no change: since k135-kaslr-2 it reads its place from the boot info whichever loader wrote it (`set_image_place`), and hibernation's resume accepts an image made at another slide (k135-kaslr-3's `same_place`).

## Bugs

None in the product. While writing the tests, 7 of the page-table host checks failed on the first run. The cause was the tests' own ordering: the ELF tests run first and left `g_kernelSlide` set in the shared global, and the page-table checks assumed none. `longmode_tests` now starts from no move and no slide, as stage 2 does.

## Tests

| Test | Result | What it showed |
|---|---|---|
| `stage2-test` (host) | 445 checks, 0 failed | New: an ET_EXEC kernel is never slid; an ET_DYN one is, by whole 2 MiB pages, never 0, all inside the gigabyte, entry and lowest address moved with it, bytes where they were, and it says so; 40 more loads land on another step at least once; an identity-mapped ET_DYN kernel is not slid. The window maps slide + x to x + moved, nothing below the slide. **The build's real kernel:** slid, its relocations applied, its entry the file's plus the slide |
| `smp64-test` | passed (28 s) | Three BIOS boots: `running 4 MiB up`, `356 MiB up`, `656 MiB up from its linked addresses (K135)` |
| `hibernate64-test` | passed twice (95 s, 95 s) | The image made at one slide, resumed by a boot at another (k135-kaslr-3's `same_place`), now on BIOS too |
| `gdb64-test` | **failed** at first, then passed 2 of 2 after the test fix below (200 s, 12 s) | The stub follows the slide (qOffsets): gdb named every frame. The test expected the linked addresses |
| `netdebug64-test` | **failed** at first, then passed after the test fix | The same: gdb over the network |
| `crash64-test`, `crashrec64-test` | passed (27 s, 9 s) | Backtraces named through `image_slide` |
| `suspend64-test` | passed (106 s) | |
| `fault64-test` | passed, all 10 (210 s) | `fault-rodata`: a write at 0xffffffffa5128160, `fault-nx`: a fetch at 0xffffffffb7f4e7a0 - slid, and still caught and named |
| `protect64-test` | passed (109 s) | |
| `boot64-test` | passed (568 s) | |
| `uefi-place64-test` | passed (53 s) | The UEFI loader, after `relocate.h`'s guard: unchanged |

## The two gdb tests (TheKernel)

They expected rip at `0xffffffff80xxxxxx` and broke at the linked address read from the ELF with `nm`. gdb itself was right: its symbols are moved by the stub's qOffsets, and it named every frame. `break *ADDRESS` is absolute, though, and the address was the linked one: `Cannot access memory at address 0xffffffff80195f50` (nothing is mapped below the slide, as intended).

- **`gdb-test.sh`:** the kernel says how far it is moved before it waits for gdb (`running N MiB up from its linked addresses (K135)`). The breakpoint is the linked address plus that (worked out in Python, since the shell's arithmetic is signed 64-bit). The check that gdb names the stop `kernel64::selftest::run` is now the proof that gdb's own relocation and the kernel's agree. rip is checked anywhere in the window's gigabyte plus a slide (`0xffffffff[89ab]...`).
- **`netdebug-test.sh`:** its gdb commands are fixed before the boot, so the slide isn't known yet. The breakpoint goes by name (`set language c`, `break *'kernel64::devices::offer'`), moved by gdb. After the run, the kernel's own line gives where `devices::offer` must be, and rip at the stop must be exactly that.

These were the only x86 checks that expected linked addresses. A search of every script found the others are AArch64's (not slid) or already accept either (`log-test.sh`'s peek: "not allowed" or "nothing there").

## Testing note

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
