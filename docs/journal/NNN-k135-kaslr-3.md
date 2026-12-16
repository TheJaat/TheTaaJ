# The kernel at a random virtual address on every UEFI boot (k135-kaslr-3)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-15. On `k135-kaslr-2`, with `hib-fix-1` merged in (its bug made this step's hibernate tests fail; journal `NNN-hib-fix-1`). K135's last step on the UEFI path. The night's list, item 1; the user's yes (2026-12-15): K135's steps 1-3 go on top of tomorrow's full test if tonight's tests pass.*

## Why

Steps 1 and 2 made the x86 kernel position-independent and able to run moved, behind `slide=random`. A move that has to be asked for protects nobody, so this step makes it the default. The UEFI loader now moves the kernel's virtual addresses to a random 2 MiB step inside its gigabyte on every boot, and `noslide` on the command line keeps the linked addresses for debugging. The BIOS loader (stage2) is a later item on tonight's list (item 8); until then a BIOS boot runs at the linked addresses, as before.

## What changed

- **TheBootloader `src/boot/uefi/main.c`:** `LoadKernel`'s slide flag is `!LineHas(CommandLine, "noslide")`. `slide=random` from step 2 still works, because it is now simply the default.
- **TheKernel `src/ipc.rs`, hibernate's restore:**
  - **The problem:** a hibernation and its resume are two boots, and each now runs the kernel at a different place. Before, the restore refused an image whose `hibernate_resume` address differed from this boot's.
  - **The check now:** the two addresses must differ by a whole number of 2 MiB steps (the loader's only kind of move) and both lie in the kernel window. The text must be byte for byte the same, as before. No relocation falls in `.text` (step 1), so the hash is the same at any slide.
  - **The jump:** it goes to the image's own address of `hibernate_resume`. That is where the image's page tables, loaded there, map the image's code. The trampoline's tables map that address to the image's frame (`entry_physical`), and this boot's `hibernate_enter` stub at this boot's address.
  - **No collision:** the stub has a page to itself, and the two kernels differ by whole 2 MiB steps, so the image's `hibernate_resume` page never lands on this boot's stub page.
- **TheKernel `scripts/uefi-place-test.sh`:** the first boot asks for `noslide` and must run at the linked addresses. Boots 2-4, given no option, must say `running N MiB up`.
- **TheKernel `scripts/hibernate-test.sh`:** with `UEFI=1`, the hibernating boot and the resuming boot must both say they were moved, and the two addresses are printed. The resume across two different slides is what this test is for.
- **TheTaaJ `Makefile`:** `hibernate64-uefi-test`, the hibernate test through OVMF and the UEFI loader, is added to TEST64_PARTS.

## Bugs

1. **Both hibernate tests failed, `hibernate64-uefi-test` and `hibernate64-test` ("the shell did not keep its variable through the resume").**
   - Not this step's fault: the BIOS one runs unmoved, and `combined-m3-1` without K135 failed the same way.
   - It was `hib-fix-1`'s bug. The resume's far return wrote two words into a sleeping thread's stack, and pkg-rollback-1 had moved which thread that was. Found, fixed and proved there (journal `NNN-hib-fix-1`), and merged in under this step.

## Tests

All on MaK-WSL under KVM, with `hib-fix-1` merged in:

| Test | Result | What it showed |
|---|---|---|
| `hibernate64-uefi-test` (new) | passed, 2 of 2 (116 s, 94 s) | Hibernated with the kernel at `0xffffffff8a300000`, resumed by a boot running it at `0xffffffffbe300000`; the shell kept its variable |
| `hibernate64-test` (BIOS, unmoved) | passed, 2 of 2 | |
| `uefi-place64-test` | passed, 2 of 2 (56 s, 54 s) | `noslide` at the linked addresses; moved by default; `place=random slide=random` at three addresses |
| `boot64-uefi-test` | passed (615 s) | The whole UEFI boot test with the kernel moved by default |
| `stage2-test` | passed | |

Before `hib-fix-1` was found, `boot64-uefi-test` (884 s) and `uefi-place64-test` had also passed on this step, and both hibernate tests had failed with that bug's fault.

## Testing note

- Automated: as in "Tests" above. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
