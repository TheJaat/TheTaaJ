# Shared libraries and prepared images: the design, and imaged's protocol (shlib-1, K216, J90)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-09 (this entry written 2026-12-10). On `main`; `imaged-1` and `shlib-2` are on top of it. It can be merged alone: it changes no program, only documents and a protocol nobody speaks yet.*

## What was asked

K216, J90 and K212's step 3: one design for shared libraries and prepared images. The protocol libc and imaged speak, as TheJat-WSL decided it (TheJat-WSL's mailbox message 7).

## What was done

- **`docs/shared-libraries.md`**: the design, as one plan.
  - It takes a subset of ELF's dynamic linking: DT_NEEDED, RELA relocations, `-z now`.
  - The linking is done ahead of time by a service, `imaged`, not by an interpreter inside the program. The kernel keeps starting only static images, so it gains no dynamic linker. That is K212's condition: fast starts, never at the cost of the microkernel.
  - A static program never asks imaged anything: its start is unchanged.
  - Prepared images are sealed (J58), so the asker cannot change what init starts.
- **`idl/imaged.idl`**, and from it `protocols/src/imaged.rs`, `protocols/include/taaj/imaged.h` and `docs/protocols/imaged.md` (`make idl`):
  - Prepare carries the program's sealed file and a channel for the answer;
  - Prepared answers IMAGE, NOT_DYNAMIC, REFUSED or NOT_NOW, with a reason and the image;
  - Version.
  - Its layouts are in `idl/abi.lock`.

## Bugs

1. **Prepare had no answer channel.** In the first version, imaged answered on the channel it was asked on. But a service's channel is every asker's: two programs asking at once could each read the other's answer.
   - **Fix:** Prepare carries a channel of the asker's own for the answer, as every request to a service here does (92e301d4).
   - **Proof:** `make idl-check` passes, with abi.lock updated before any release. imaged-1 answers on that channel.
2. **No journal entry at first.** shlib-1 was pushed with its design written up only in `docs/shared-libraries.md`. ready-check (`tools/ready-check.py`) wants one entry per branch, so Track D found it could not pass. This entry is that fix, written the day after.

## Testing note

shlib-1 changes no program, so there is nothing to boot.
- `make idl-check`: every protocol is what idl/ says, no released layout changed under its version, and the C headers compile. Passed on 2026-12-10.
- `tools/lanes-check.py`: passed.

**Boot tests: none.** The protocol is first spoken in `imaged-1`, whose tests are `imaged64-test` and `aarch64-imaged-test`.
