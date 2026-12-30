# boot-fast-2: the kernel's programs packed, and the quick boot's wiring checks left to the tests

*Journal entry · TheJat-WSL, 2026-12-30 (M6, speed). On boot-fast-1 (37f726811; origin/main 662eef33e, TheKernel 96ce7222).

TheTaaJ:
- `tools/lz4pack.c` (new);
- `Makefile`: user64 packs, kernel64 and the self-build spec use `packed-programs`;
- `tools/selfbuild-driver.py`, `tools/self-build-plan-test.sh`.

TheKernel:
- `kernel64/src/lz4.rs` (new), `lib.rs`, `programs.rs`, `ipc.rs` (the launcher's two lines);
- `reclaim.rs`, `pressure.rs` (the cache let go);
- `selftest.rs`, `selftest/user.rs`, `devices.rs`;
- `Cargo.toml` (`packed-programs`);
- `scripts/quickboot-test.sh`.*

## Why

boot-fast-1 split a UEFI boot of the quick ISO (KVM, 2 CPUs) into four parts:

| Part | Time |
|---|---|
| Firmware | ~0.92 s |
| The loader, reading the kernel from the CD | ~1.2 s |
| The kernel's start to init | ~420 ms |
| User space to the shell's prompt | ~100 ms |

This entry takes the two big ones.

**The loader.** It already reads the kernel in one call: `ReadFile` is one `File->Read` of the whole file. So the time scales with the file's size, 19.4 MB at about 18 MB a second through the firmware's CD driver. BIOS's stage 2 reads it in 1 MiB windows, the same way.

16.5 MB of the file is the programs the PC's kernel carries (`programs.rs`), already stripped. They pack well: plain LZ4 (TaajFS's packer) gets them to 62 %, a packer that tries 8 earlier places per match to 54 %, and gzip to 46 %. LZ4 unpacks an order of magnitude faster than inflate, and the format is ours already (TaajFS's extents).

**The kernel.** On a quick boot (`selftest=quick`, the boot for use since K259) the timer self-test took about 250 ms, and the devices about 160 ms.

## What changed

**The programs packed** (`packed-programs`).
- `tools/lz4pack.c` writes `build/packed64/NAME` for each program `programs.rs` names with `program!`. The format is the magic `TLZ4`, the size, then one LZ4 block.
  - Greedy matching, the longest of 8 earlier places.
  - Each block is unpacked again by its own decoder and compared with the file before it is written.
  - An unchanged file is not rewritten (cargo would build the kernel again), and a program no longer built has its packed file removed.
- It is C, as `fill-symbols.c` is, because TheTaaJ's own build runs it (step 4 of `selfbuild-driver.py`, built there for TheTaaJ). `self-build-plan-test` compares the two kernels, and one program makes both.
- The programs the kernel loads by their static stay as built: the user check, keeper, and the self-tests' own programs (`raw_program!`, all small).
- Only the Makefile's kernel64 and the self-build use the feature. The kernel-build test and the fault, big-image, gdb and crash kernels include the programs as built, as before.
- `kernel.elf`: 19.4 MB to 12.1 MB.

**Unpacked once a boot, and shared** (`programs::Program`, `kernel64::lz4`).
- A built-in program's first start unpacks it into a sealed memory object, kept in `UNPACKED`.
- Every start then loads it with `load_sealed` (or `load_sealed_as` for an exec). Its code and constants are that object's frames, shared, as a program from the disk shares its file's (J29). So a second start does less than before boot-fast-2: before, each start copied every page from the kernel's image.
- The cache is let go:
  - when reclaim gives back less than it wanted;
  - when a call first waits for memory (`retry_for_memory`, which also covers machines with no paged objects);
  - when the unpacked copy finds no frames.
  Only copies nothing else holds are let go: a running program's stays cached and shared until it ends.
- The decoder never reads or writes past an end, and refuses a block that does not make exactly its size. Damaged and no room are told apart: not executable, against out of memory, which retries.
- The first decoder copied byte by byte through Vec's checks: about 170 MB a second in the kernel, 17 ms for the 2.7 MiB mnt, about 70 ms on the boot. The second copies 16-byte words into a buffer with 32 bytes of slack, and match chunks of 16 or 8 bytes where the offset allows: about 2 GB a second.
- One boot measured 31 programs, 12.4 MB unpacked: 6.9 ms of decoding, plus 8.9 ms to fill their objects.

**A quick boot's self-tests.** Test boots have no menu and still run everything.
- Kept: the timer interrupts at its rate (the first and second interrupt, ten in their window), and the clock keeps to the counter. These check this machine.
- Now only on full boots:
  - late interrupts, interrupt time, and interrupt time by kind (about 100 ms of ticks). They check the kernel's own clock and accounting code: wiring, as threads and IPC are, which quick boots already left to the tests.
  - a display's screens' budget (9 × 8 MiB taken and freed): the kernel's count. Its one hardware-touching part, a refused ask leaving no IOMMU mapping, is still covered on every boot by the DMA check after it.
- `quickboot-test.sh` fails if a quick boot runs any of them.
- The TSC's rate on a quick boot was already the stated one (kvmclock, CPUID 0x15), with the PIT not read (boot-9).

## Before and after

Quick ISO by UEFI, KVM, 2 CPUs, under the perf lock: boot-fast-1 against this branch, ten boots each, alternated. Medians:

| Moment | boot-fast-1 | boot-fast-2 |
|---|---|---|
| QEMU start to the kernel's first line (serial) | 2.238 s | 1.849 s |
| QEMU start to the shell's line (serial) | **2.861 s** | **2.346 s** |
| init's start, ms after the kernel's start (own clock) | 421.6 | 317.7 |
| init done launching | 458.6 | 359.4 |
| the desktop's first frame | 470.6 | 365.3 |
| the shell's prompt | **523.2** | **392.5** |
| init's start to the shell's prompt | 110.0 ms | 78.1 ms |

- The kernel's first line comes about 0.4 s earlier: the loader reads 7.3 MB less.
- init starts 104 ms earlier: the wiring checks and the screens' budget are not run.
- init to the shell is shorter too, unpacking included. The CPUs had less to do: no copying of pages at each start.
- quickboot64-test (UEFI from a virtio disk, as an installed system boots) reached the shell in 1.083 s.

**bench's spawn row** (quick ISO, 2 × 5 runs): 1760-3090 µs before, 1699-3162 µs after.
- Another lane's bench machine ran meanwhile, so the minimums are the comparable figures, and they are the same.
- The row starts taajbench from the disk, which this does not touch.

## Not done

- **A quiet serial port.** A boot writes about 21 KB on COM1, a VM exit a byte (about 10-15 µs under KVM): some 0.2-0.3 s of CPU across the boot, not measured on its path. On machines with a virtio console, logd already takes the console from the serial line (K280); bench's machine has one.
  - A quiet mode would keep the kernel's lines in the ring for logd and the serial line for failures. Left out on purpose (the coordinator: the tests and debugging read the serial port).
- **The rest of the loader's time.** Even 12.1 MB at 18 MB a second is 0.7 s from the CD. Booted from a disk it is much shorter (quickboot64: shell at 1.08 s).
  - The programs could be left out of the kernel altogether, loaded from the boot medium by init. Too big a change for this lane.
- **The timer's rate window** (ten ticks, 100 ms) stays. It checks this machine's tick, which K259 kept on purpose.
- **AArch64's kernel** carries its programs as built (the feature is the PC's alone).

## Bugs

Found by the reviewer, fixed before the commit:
- Packing in the Makefile alone broke TheTaaJ's own build and the kernel-build test: neither packs. Now a kernel feature, used where packing is done, with the packer in C for the self-build.
- Out of memory while unpacking was reported as a damaged program (NotExecutable), and so not retried.
- A program no longer built would have left its old packed file to be included silently.
- The first cache was let go at every reclaim batch, and never on a machine with no paged objects. Letting go of a copy a running program still holds would have freed nothing, and the next start would have unpacked a second one: now only copies nothing else holds are let go.

Found by measuring: the first decoder's speed (above).

Behaviour changes:
- Built-in programs' read-only pages are now shared frames of one object, as disk programs' are, not each process's own copy. A process's memory charge for a built-in drops by its code and constants.
- The cached frames are charged to no account, as the programs inside the kernel's image were not.

## Tests

- `cargo test --lib` in kernel64 (lz4: every size and kind round trip, overlapping matches, damaged blocks refused and never overrun).
- tools/lz4pack.c built with `-std=c11 -Wall -Wextra -Werror`.
- The aarch64 kernel builds.
- Boots: quickboot64-test, boot64-test, inithang64-test, handles64-test, power64-test, gui64-test, install64-test, update64-test, users64-test, crashrec64-test, aarch64-test.

## Testing note

Nothing to set. `make iso64` packs and builds as before (the packer is built by make). `python3 tools/boot-timeline.py build/image64.iso --uefi --chart` shows the kernel's first line about 0.4 s earlier than before. A quick boot's log has no `late interrupts`, `interrupt time` or screens' budget lines; a test boot still has all of them.
