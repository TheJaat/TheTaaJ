# The BIOS loader built with clang

*Journal entry #259 · a step, J23's bootloader half (the BIOS loader's C built with `clang --target=i686-elf`; MaK-WSL's, rule 5). nasm's port (J23's other half) is TheJat-VM's. K107 (Secure Boot and measured boot), planned for the same branch, is not built: see the end. Written on MaK-WSL/sched's session, overnight (the user's order of 2026-11-30: build the lanes, nothing merged).*

## Why

stage2's C was compiled with `i686-elf-gcc`, a cross compiler each machine builds for itself (toolchain/i686: `tools/setup-wsl.sh`'s longest step). Everything else in TheTaaJ that is C is built with clang, which every machine has. J23 asks for the loader to be built with it too, and later on TheTaaJ itself, with its own clang (Era 8's) and nasm.

## What changed

**1. `bootloader/config.mk`: `BOOT_CC`**, clang by default.
- With clang: `CC = clang`, and `--target=i686-elf -march=i686 -mno-mmx -mno-sse -mno-sse2 -mno-80387`. clang's i686 would otherwise use SSE registers (its default CPU for i686 has them), and nothing has set them up in the loader. The compiled objects have no SSE, MMX or x87 instruction (checked with `llvm-objdump`).
- `BOOT_CC=gcc` builds with `i686-elf-gcc` as before.

**2. `memset` in stage2** (`mem.c`). clang at -O0 zeroes a local array with a call to `memset`, where gcc wrote a loop. stage2 has no C library, so the link failed ("undefined reference to `memset'", in `iso9660_list`). It now has one, on the same `rep stos` as `memsetb`.

**3. A missing `;`** in `ISO9660FS.h`'s struct, which gcc let pass and clang warns about.

stage2 is 21,989 bytes from clang, against 20,261 from gcc.

**A tree that built the loader with gcc keeps its objects**: make does not rebuild when only the compiler changed. Delete `bootloader/build/stage2` once (not `make clean`, which deletes the disk image).

## Bugs

**1. A missing `memset`** (above, 2): found at the first link with clang, fixed before anything booted.

**2. Stage 2's host tests did not link: `cannot find -lgcc`.**
- *Evidence:* the night test of 2026-12-01 (this branch with main merged in), twice, the full run and `make test64-again`: `FAIL: stage 2's host tests`, with `x86_64-linux-gnu-ld.bfd: cannot find -lgcc` in `build/stage2-test.log`.
- *Cause:* `bootloader/tests/Makefile` links the tests with `$(CC) -m32 ... -lgcc`. With `i686-elf-gcc`, that is its own 32-bit libgcc. With clang, now the default, it is the host's linker looking for the host's 32-bit libgcc, which only gcc-multilib installs: MaK-WSL's Ubuntu 26.04 has none. My checks above built stage 2 and booted it, but never ran `stage2-test`.
- *Fix:* with clang, the tests link with clang's own runtime for i386 (`clang -m32 --rtlib=compiler-rt -print-libgcc-file-name`: `libclang_rt.builtins` from the LLVM 18.1.3 in use); with `BOOT_CC=gcc`, `-lgcc` as before (`bootloader/tests/Makefile`, with a comment saying why).
- *Proof:* `make stage2-test` in the night test's tree, under the test lock: `stage2 host tests: 181 checks, 0 failed`; then this branch's night test.

## How I checked it

On MaK-WSL, under the test lock, on 2026-11-30 (in TheTaaJ-night's built tree, `bootloader/build/stage2` deleted first; KVM):

| Test | Result |
|---|---|
| the build | each of stage2's 8 C files compiled with `clang --target=i686-elf -march=i686 -mno-mmx -mno-sse -mno-sse2 -mno-80387` |
| `boot64-test` | passed: the BIOS boot, through stage2 built by clang |
| `boot64-uefi-test` | passed (the UEFI loader was clang's already) |

A full `make test64` has not been run on this branch. `bootloader/build/stage2` was deleted again afterwards, so that the next build in that tree is the gcc one its branch expects.

## What is still missing

- **J23's other half:** nasm ported to TheTaaJ (TheJat-VM's), and the loader built on TheTaaJ.
- **`i686-elf-ld`:** `config.mk` still names it, but stage2's link uses the host's `ld -m elf_i386`; stage1 is nasm's alone. The toolchain is now needed only for the 32-bit kernel, if anything still builds it.
- **K107, Secure Boot and measured boot: not built.**
  - Secure Boot: this machine has OVMF's "snakeoil" Secure Boot firmware and its key (`/usr/share/OVMF/*snakeoil*`, `PkKek-1-snakeoil.key`), but no tool to sign a PE file (`sbsign`, from `sbsigntool`, is not installed). Installing it is the user's choice. With it, the step signs `BOOTX64.EFI` and checks that the firmware boots it, and refuses it unsigned.
  - The loader would then check the kernel's signature itself: UEFI checks only the loader.
  - Measured boot needs a TPM. QEMU's comes from `swtpm`, not installed either.

## Testing note

```
rm -rf bootloader/build/stage2 && make boot64-test
```

| Look for | You should see |
|---|---|
| the build's output | `clang ... --target=i686-elf ...` for each of stage2's C files |
| `build/boot64.log` | the BIOS boot as before |
