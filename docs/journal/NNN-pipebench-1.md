# pipebench-1 (K251, M6): a pipe's round trip beside Linux's; schedbench builds for Linux again

*Journal entry · MaK-WSL, 2026-12-23. On m5-all-1. TheKernel `pipebench-1`: `kernel64/scripts/schedbench.c`, `schedbench-test.sh`.*

## Why

M6's "done when" names IPC first: as fast as Linux on the same machine. Entry 379 measured TheTaaJ's channel round trip at about 5 µs under KVM. It also said Linux's pipes and Unix sockets "are not measured here", and no entry since has measured them (the M6 audit, 2026-12-23). So IPC had no Linux figure to meet.

While adding one, a bug turned up: **schedbench had stopped building for Linux.** images-1 (entry 989) calls `__taaj_spawn_images_hits`, which only TheTaaJ's libc has, so `tools/schedbench-linux/linux-guest.sh` failed at its `gcc` step with an undefined reference. K252's Linux comparisons could not have been run again since.

## Design

- **`pipe`:** two threads pass one byte back and forth through two pipes, 2000 round trips after one not counted. It prints the median and the 99th centile in ns. It is the same source on both systems: on TheTaaJ it goes through libc's pipes over its channels, on Linux through the kernel's pipes. That is the fair comparison for a program; the raw channel round trip (entry 379) is TheTaaJ's own floor beneath it.
- **The Linux build:** the hook's declaration and `bench_images`' body are `#ifndef __linux__`. On Linux, schedbench prints `images: not measured here (TheTaaJ's libc only)`. TheTaaJ's C is built for `*-unknown-none-elf`, where `__linux__` is not defined, so TheTaaJ's check is unchanged.
  - **Not a weak symbol:** in a static link, a weak reference does not pull its object out of libc's archive, so on TheTaaJ the check could silently become no check.
- **`schedbench-test.sh`:** the pipe line is required, "pipe not measured" fails the test, and the summary gains `pipe_ns=median/99th`.

## Bugs

1. **schedbench did not build for Linux since images-1.**
   - **Evidence:** `gcc -D_GNU_SOURCE -O2 -static -pthread schedbench.c` gives four "undefined reference to `__taaj_spawn_images_hits`" errors, in `bench_images`.
   - **Cause:** a TheTaaJ-only libc function, called unconditionally.
   - **Fix:** above.
   - **Proof:** the same command now builds; the binary runs on the host and prints the pipe line and the images line as above. TheTaaJ's flags (`--target=x86_64-unknown-none-elf` and `aarch64-unknown-none-elf`, `-Wall -Wextra -Werror`) compile it with no warning.

## Tests

- Host: as in the proof; `sh -n schedbench-test.sh`; the summary's `pipe_ns` extraction tried on a sample line.
- **To run (the machine was under M4's full test while this was written):**
  - `make schedbench64-test` on 1, 2 and 4 CPUs;
  - `tools/schedbench-linux/linux-guest.sh` with the host's kernel, on the same QEMU.
  - The two `pipe` lines, side by side, are IPC's first Linux comparison (K251).

## Not done

- Unix sockets: TheTaaJ's libc has no `socketpair` or AF_UNIX.
- K251's direct switch itself: after this comparison says how far there is to go.

## The goals

Measure before changing: M6's IPC goal gets the Linux number it never had, and K252's Linux half can run again.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `schedbench all 1` | among its lines, `schedbench: pipe N ns round trip, 99th M ns (2000 round trips, 2 threads, 1 byte)` |

Automated: `make schedbench64-test` (the pipe line is required); the Linux half: `tools/schedbench-linux/linux-guest.sh KERNEL WORK LOG`.
