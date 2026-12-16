# What Milestone 1's full test found (m1-fixes-1)

*Journal entry #832 · MaK-WSL, 2026-12-14. On `mnt-disks-1`. Milestone 1 part A.*

## The test

TheJat-WSL's N4, on `1ce403bfc4` / kernel `142b0b9234`: 238 timed parts, 235 passed. `aarch64-crashrec-test`, `boot64-test` and `riscv64-test` did not. Alone afterwards, `boot64-test` passed and the other two failed again.

## Bugs

1. **A second AArch64 kernel no longer fitted on the boot partition.** `aarch64-crashrec-test`, every time.
   - Evidence: `Disk full` from mcopy, putting the fault kernel beside the kernel.
   - Cause: the kernel is 8,446,153 bytes, and the test's partition was 16 MiB: 8,175,616 free.
   - Fix: 32 MiB. An installed system always had that (`install.rs`): no user's disk is short. The PC's boot image stays at 16 MiB, with 6.3 MB free, and only ever holds one kernel.
2. **Two makes built RISC-V's C library at once.** `riscv64-test`, in the full test.
   - Evidence: `FileNotFoundError: build/c-riscv64/libc.a.new` in `thin-archive.py`, after "Blocking waiting for file lock on build directory".
   - Cause: `kernel-riscv64` builds `ctls` with a make of its own, beside the `cprogs-riscv64` another part had asked for. Each writes `libc.a.new` and moves it away. In `main` already.
   - Fix: a lock for the whole of it, its programs too (both write `ctls.o`). x86_64's and AArch64's have no second make in a build.
3. **The check for kept TLB entries was luck on four harts.** `riscv64-test` alone, boot `smp4`.
   - Evidence: "0 switches kept what the TLB held, 20 forgot it"; every tag given back.
   - Cause: a switch keeps something only if the program ran on that hart before. The check runs 16 short programs: 16 first runs and 4 moves make the 20. The kernel did nothing wrong.
   - Fix: at least one is asked for on one hart, where every program comes back to the same one. On more, that all tags are given back.
4. **A boot failed for a clock that was right.** `boot64-test`, in the full test.
   - Evidence: "the PIT measured the TSC -240284 ppm from the rate stated". The same line: no window clean, the windows 501,870 ppm apart. The rate in use was KVM's, not the PIT's.
   - Cause: the check allowed 20% when no window was clean, a number taken from the worst seen until then.
   - Fix: 20%, or as far as the windows are apart if that is more. With clean windows nothing changes: 1000 ppm, or 5000 with few.

## Results (2026-12-14, on MaK-WSL)

| | |
|---|---|
| `aarch64-crashrec-test`, `boot64-test` | passed |
| `aarch64-uefi-test`, `aarch64-secureboot-test`: the same boot partition | passed |
| `riscv64-test` | passed, 4 of 4; `smp4` kept 2, 1, 1 and 2 - how near 0 always was |
| the two RISC-V makes side by side (`make -j4 kernel-riscv64 riscv64-disk`, the library made anew) | before: 4 of 5 builds failed, as in N4; after: 0 of 5 |
| N4's own logs, checked again | the clock's and `smp4`'s checks accept them |

The first `riscv64-test` run here ended with 0 and had booted nothing: "qemu-system-riscv64 not found ... its boots are not run". The emulator was not on that tree's PATH. It is not counted above.

## Testing note

- Automated: `make aarch64-crashrec-test`, `make riscv64-test`, `make boot64-test`; `make -j4 kernel-riscv64 riscv64-disk` after `touch libc/c/*.c` for bug 2.
- By hand: nothing to see; no program or driver changed.
