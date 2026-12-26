# k161-pagesize-2 (K161): the whole system booted at 16 and 64 KiB pages

*Journal entry · MaK-WSL, 2026-12-25. On k161-pagesize-1 with k161-2 merged in (the shell's last two 4096s). TheKernel at k161-pagesize-2 (90b7a7c). TheTaaJ: Makefile (`A64_PAGES`, `EXPECT_BROKEN`), user/user.ld and user/cxx.ld, the drivers blk, nic, hid, vsound and vconsole, swapd, libc/src/threads.rs, user/src/bin/threadcheck.rs and heapswap.rs. TheKernel: abi (`MmioDeviceInfo::offset_in_page`, `stack`'s note), kernel64/src/reclaim.rs, selftest.rs and selftest/user.rs, and the scripts thread-test.sh, swap-test.sh, heapswap-test.sh, pages-test.sh and pages.c. No .service, .manifest or protocol change.*

## Why

Entry 350 boots the AArch64 kernel with 16 and 64 KiB pages in `aarch64-test`, but only as far as init going idle: no disk, no shell, no files, no swap, no network. k161-pagesize-1 and k161-2 took out the 4096s that a reading found and were never booted at bigger pages. This step boots the whole system at 16 and 64 KiB pages, with the tests the 4 KiB system passes, and fixes what failed.

## What changed

- **Makefile, `A64_PAGES=16k` or `64k`:** every AArch64 target then builds the kernel with `pages-16k`/`pages-64k` (its own target directory, the one aarch64-test.sh's jobs use, and image `build/aarch64/Image-pages-16k`/`-64k`) and boots that. `CPU=max` is exported (a cortex-a72 has no 16 KiB granule) and `PAGE_KIB` (16 or 64), which the check scripts count pages in. So `make aarch64-keys-test A64_PAGES=16k` is the typed session at 16 KiB. Anything else is an error.
- **abi `MmioDeviceInfo::offset_in_page(page_size)`:** was `registers % 4096`. The drivers pass `taaj::page_size()`.
- **The kernel's disk self-test** asks for blk's DMA memory (the table's 4 KiB pages) in the kernel's pages, rounded up, as init does since k161-pagesize-1.
- **The frames self-test** tries the big-page block only when more memory is free than one big page; otherwise it says so.
- **Program layout (user.ld, cxx.ld):** with `TAAJ_SEGMENT_SPACING` (AArch64, RISC-V, LoongArch), the code starts at `0x400000 + SIZEOF_HEADERS` and each later segment keeps its place inside 64 KiB, not 4 KiB. An address and its byte's file offset now agree within 64 KiB, so a kernel with 16 or 64 KiB pages can map the sealed file's own pages (J29, K87). Each file got 3696 bytes smaller (the old 4 KiB gap before the code, less the headers: primes 23408 to 19712 bytes). x86-64 programs are unchanged (no `TAAJ_SEGMENT_SPACING`).
- **libc `main_stack`** rounds the stack's size to the machine's page, as the kernel's loader does.
- **threadcheck's COW line** counts the machine's pages its 64 4-KiB blocks lie in (64 at 4 KiB, 16-17 at 16 KiB, 4-5 at 64 KiB), and says the blocks: `threadcheck: 17 pages of the program's own data (64 blocks of 4 KiB) copied on write ...`. thread-test.sh checks the count for `PAGE_KIB`.
- **How much is moved under memory pressure, in bytes:** the kernel's reclaim takes at most 256 KiB of pages in one go and aims 1 MiB above the pressure level. swapd writes when 256 KiB of pages wait. These were 64 pages, 256 pages and 64 pages whatever a page's size. At 4 KiB the numbers are the same as before.
- **heapswap:** `zero` counts what the discard gave back from just before it; `hostile`'s off-a-page STORE is as much of one as a message may hold.
- **Test scripts:** swap-test.sh and heapswap-test.sh count pages in `PAGE_KIB`. pages.c asks `sysconf(_SC_PAGESIZE)`, and its slack and its copy-on-write data are in bytes. pages-test.sh gives 64 KiB boots a 16 MiB volume. The boot test's `broken` expectation differs at 64 KiB (bug 9).

## Bugs

1. **The disk self-test panicked at 16 KiB pages: blk read another device's registers.**
   - Evidence: the first `aarch64-keys-test A64_PAGES=16k`: `[blk] 0xa003e00 virtio kind 2: registers in the page at 0xa000000, 4240 KiB DMA ...`, then `[blk] the device would not start: these are not a virtio block device's registers`, `[blkcheck] FAILED: the driver does not answer` and `KERNEL PANIC ... blk should end when its last client goes, left: Some(5)`.
   - Cause: `MmioDeviceInfo::offset_in_page` was `registers % 4096`. The kernel maps the machine's page around the registers: at 16 KiB, QEMU's place at 0xa003e00 is 0x3e00 into its page, and blk read 0xe00 in, which is another place's registers. Every virtio-mmio driver (blk, nic, hid, vsound, vconsole) used it.
   - Fix: `offset_in_page(page_size)`, given `taaj::page_size()`. A size that is no power of two counts as 4 KiB.
   - Proof: the abi host test `a_memory_mapped_device_survives_the_trip_through_bytes` checks 4, 16 and 64 KiB (0xe00, 0x3e00, 0x3e00; 0x200, 0x3200, 0x7200 for 0x0a017200), and a page size of 0 or 12 KiB. Hand mutation: back to `% 4096`, the test fails (103 pass, 1 fails). Boots: every test below at 16 and 64 KiB reads its disk through blk; `aarch64-net-test` drives nic.
2. **The disk self-test gave blk 4 times its DMA memory at 16 KiB, and 16 times at 64 KiB.**
   - Evidence: the same log, `4240 KiB DMA` (265 pages of 16 KiB) where blk's table says 1060 KiB.
   - Cause: `BLK_DMA_PAGES` (9 + 8 * 32) is in 4 KiB pages, the devices table's unit. The self-test took it as the kernel's pages. This is k161-pagesize-1's init bug, a second copy of it in the kernel.
   - Fix: the bytes, divided by the kernel's page and rounded up.
   - Proof: not shown by a line. At 4 KiB the number is the same; at 16 and 64 KiB the self-test passes in every boot below.
3. **A 64 KiB kernel panicked at boot on a 512 MiB machine.**
   - Evidence: the first `aarch64-keys-test A64_PAGES=64k`: `[memory] 7959 frames free of 24576 (497 MiB)`, then `KERNEL PANIC: ... selftest.rs:117:48: no free block for a big page`.
   - Cause: a big page is 512 MiB with 64 KiB pages. The frames self-test always took one, and a 512 MiB machine has a single 512 MiB block, the kernel's own. Entry 350 gave its 64 KiB boots 2 GiB, so the kernel could not boot on a smaller board at all.
   - Fix: the block is tried only when more is free than one big page. Otherwise the line says `less free memory than one big page (512 MiB): no block for one tried`. With more free, a block must still be found and given back whole.
   - Proof: every 64 KiB boot below has 512 MiB or less (the swap tests 192 MiB) and passes. aarch64-test.sh's 2 GiB pages-64k jobs still need the tried line (`a 2 MiB block and back`).
4. **swap-test failed at 16 KiB: `swap memory was not read back as written`.**
   - Evidence: `swapcheck: 160 MiB of swap memory: 10240 pages written and read back in 3269 ticks; every page as written`, where the check wanted 40960 pages.
   - Cause: the check counted 4 KiB pages. swapd and swapcheck were right.
   - Fix: `$((160 * 1024 / PAGE_KIB))`, and `/var/swap`'s pages in `PAGE_KIB` too.
   - Proof: the check part run again on the saved 16 KiB log passes (`/var/swap holds 10304 pages, and none of swapcheck's markers as written`). `aarch64-swap-test` passes at 16 and 64 KiB and at 4 KiB.
5. **heapswap-test failed at 16 KiB: three counts in 4 KiB pages.**
   - Evidence: `heapswap: touch (reserve): 2048 pages` (the check wanted 8192) and `pressure: 160 MiB of heap: 10240 pages`.
   - Cause: the checks counted 4 KiB pages.
   - Fix: `TOUCH_PAGES` and `PRESSURE_PAGES` from `PAGE_KIB`.
   - Proof: `aarch64-heapswap-test` passes at 16 and 64 KiB and at 4 KiB.
6. **heapswap zero: `129 of 128 discarded given back` at 16 KiB.**
   - Evidence: the same log. 4 KiB logs say `128 of 128`.
   - Cause: the count started at `written`, before the reader thread's join. The join gives back the reader's stack, and at 16 KiB one of its pages fell into the count. The kernel's discard uncharges exactly the pages it frees (`discard_paged`).
   - Fix: counted from just before the discard.
   - Proof: `aarch64-heapswap-test` at 16 KiB: `128 of 128`. At 4 KiB unchanged.
7. **heapswap hostile: swapd never saw the forged STORE at 16 KiB (`swapd did not refuse a STORE off a page's start`).**
   - Evidence: no `[swapd] refused: a pager message for an offset off a page's start` line at 16 KiB.
   - Cause: a whole page's STORE is HEADER + 16384 bytes, more than `MESSAGE_MAX` (16 KiB). `taaj::send` refused it before swapd saw it. Only the kernel's own `kernel_send` may send whole big pages. A program cannot forge a full STORE at 16 or 64 KiB at all, so this is no hole, but the check tested nothing.
   - Fix: send as much of one as a message holds. swapd's offset check reads it the same way, before it looks at the length. At 4 KiB it is the whole STORE, as before.
   - Proof: `aarch64-heapswap-test` passes at 16 and 64 KiB, the refusal line among its checks.
8. **No program's code was shared with its file at 16 or 64 KiB (pages.c: `a child from a sealed file has its code shared with it`).**
   - Evidence: `pages: the child held 2128 KiB, not 16 pages under a copy of every segment, 1984 KiB (208 KiB too many): its code is not shared`. The cow child's `a written page of the file's data cost 0 KiB` failed the same way.
   - Cause: entry 350 linked AArch64 programs with each segment's address agreeing with its file offset within 4 KiB only (text at file 0x1000, address 0x400000). The loader maps a file page only where the two agree within the machine's page (`Image::page`, `page_offset % PAGE`). At 16 and 64 KiB every page of every program was a copy at each start: J29 and K87 were lost there.
   - Fix: user.ld and cxx.ld keep the place within 64 KiB, and the code starts after the headers (above). No padding: lld puts each segment straight after the last.
   - Proof: `llvm-readelf -l` of the new primes: text 0x190 at 0x400190, constants 0x3c20 at 0x413c20, data 0x42f0 at 0x4242f0. The shell: 0x8ec60 at 0x49ec60, 0xadb10 at 0x4cdb10. pages.c at 16 KiB: `held at the start of main: 1728 KiB ... the program's segments: 1664 KiB writable, 352 KiB code and constants`, and the sharing check passed. pages.c's cow data was also too small for the bigger pages: three 4 KiB pages in one or two pages shared with other data, all copied at the start. It is now three 64 KiB pages on a 64 KiB boundary, written at `P`.
9. **At 64 KiB the boot test's `broken` file is started, not refused (`no output matching "^error: broken is not a program"`).**
   - Evidence: `[process] unknown reason at 0x75599e039c in user mode`, `broken was killed by the kernel (it broke a rule)`.
   - Cause: `broken` is primes' first 300 bytes. A program file reaches the kernel as a memory object, whole pages, and past the file's end it reads zeros. The ELF checks can only hold segments to the object's size. Up to 16 KiB primes' segments end past the cut's last page and it is refused. In one 64 KiB page they all fit: it is loaded, and its first instruction (zeros, UDF) kills it (exception class 0, "unknown reason", which is right). The same is true at 4 KiB of a file cut inside its last page. Nothing is harmed: the process breaks a rule and is killed.
   - Fix: none in the kernel in this step. It would need the file's length to travel with the image (shell, init, spawn and exec calls, posix_spawn, imaged), which is an ABI change. Recorded in K161's row. `EXPECT_BROKEN` in the Makefile wants `broken was killed by the kernel` when `A64_PAGES=64k`, and the refusal otherwise.
   - Proof: the 64 KiB typed session's check passes with it. 4 KiB and 16 KiB still need the refusal (`aarch64-keys-test` at 16 KiB passed with it).
10. **threadcheck's COW line said "64 pages" at any page size.**
    - Evidence: noted in k161-pagesize-1 ("its message's 64 pages is then 16").
    - Fix: above. At 16 KiB it said `17 pages` (the static is 4 KiB-aligned, so it spans one page more).
    - Proof: `aarch64-thread-test` at 16 and 64 KiB.
11. **libc's main stack was up to a page smaller than the one mapped at 16 and 64 KiB.**
    - Evidence: found in reading. `abi::stack::size` rounds to 4 KiB, and the kernel then rounds to its page (`elf.rs`). `pthread_getattr_np` reported `stack::size`'s.
    - Fix: rounded to `taaj::page_size()`.
    - Proof: by reading. At 4 KiB the same number. No test reads it at bigger pages.
12. **At 64 KiB, memory ran out under swap pressure on 192 MiB: heapswap's 160 MiB was ended, and swapd was killed.**
    - Evidence: `aarch64-heapswap-test A64_PAGES=64k`: `[memory] memory short: 0 clean pages of paged objects given back, 32 sent to their pagers first`, then `"heapswap" killed: out of memory - the machine has none left, and it was chosen, with 100 MiB`. `aarch64-swap-test A64_PAGES=64k`, during the file service's restart: `"swapcheck" killed: out of memory ... with 111 MiB`, `[memd] no memory left, and no program to end for it` (five times), then `"swapd" killed: out of memory - the machine has none left`. Both pass at 4 and 16 KiB.
    - Cause: three amounts that meant bytes were written as page counts. Reclaim's `BATCH` (64 pages a go) and swapd's `BATCH` ("256 KiB of 4 KiB pages", 64) are 4 MiB at 64 KiB. Each STORE is its own kernel message of a whole page in swapd's queue, and swapd held up to 4 MiB of them before writing. That is memory taken while memory is short, 16 times what was meant. Reclaim's `ABOVE` (256 frames) went from 1 MiB to 16 MiB. The system itself also holds more at 64 KiB (`mem` after boot: 72 MiB used, 42 at 4 KiB).
    - Fix: in bytes. 256 KiB a go and 1 MiB above (`reclaim::pages_of`), swapd's `BATCH_BYTES` 256 KiB (`batch(page_size)`). At least one page each.
    - Proof: `aarch64-heapswap-test A64_PAGES=64k` on the same 192 MiB then passed: `heapswap: pressure: 160 MiB of heap: 2560 pages written and read back in 6123 ticks`. In `aarch64-swap-test A64_PAGES=64k` the first swapcheck passed (`2560 pages ... in 6052 ticks`), and no program was ended for memory. The second, across the file service's restart, had not ended when the test's waits ran out (its first had taken 60 s, the host loaded with other boots: init said it looked late 112 times). Run again, the whole test passed on 192 MiB (`2560 pages ... in 16083 ticks`, then `in 5362 ticks`). At 4 KiB the numbers are unchanged (64, 256, 64).
13. **pages.c failed 22 of 117 checks at 16 KiB, and 6 at 64 KiB.**
    - Evidence: `pages: failed: a page out of reach (errno 22)` and 20 more like it (EINVAL), then at 64 KiB `pages: failed: a file of 64 pages (errno 28)` (ENOSPC) and `only 7 pages of code and constants in the program headers: nothing to measure sharing by`.
    - Cause: `#define P 4096L`, so every mprotect and madvise at `p + n * P` was off a page's start. pages-test.sh's volume is 4 MiB, and 64 pages of 64 KiB is 4 MiB. The sharing check's slack of 16 pages is 1 MiB at 64 KiB, more than the whole program's code.
    - Fix: `P = sysconf(_SC_PAGESIZE)` first thing in main. The slack is `SHARE_SLACK` (64 KiB, the old 16 pages of 4 KiB). The page-table bound for 16 MiB read first is 16 pages. The 64 KiB volume is 16 MiB. The cow data is three 64 KiB pages (bug 8), and the child's writable memory is counted without it: it is the file's pages, shared and not counted (K87).
    - Proof: `aarch64-pages-test` passed at 16 KiB (`held at the start of main: 1728 KiB ... 1904 KiB writable, 352 KiB code and constants`), 64 KiB (`1984 KiB ... 1920 KiB writable, 448 KiB`) and 4 KiB (`1648 KiB ... 1896 KiB writable, 332 KiB`), every one of its 118 checks.

## Tests

Boots, each alone under the test lock (`flock /tmp/taaj-test64.lock nice -n 19 make ...`), with the final code unless the row says otherwise:

| Test | 16 KiB | 64 KiB |
|---|---|---|
| `aarch64-keys-test` (the typed session: shell, files, `disk check`, `mem`, jobs; then the busy boot) | passed | passed (with `EXPECT_BROKEN`) |
| `aarch64-swap-test` | passed | passed (192 MiB) |
| `aarch64-heapswap-test` | passed | passed (192 MiB) |
| `aarch64-thread-test` | passed (`17 pages ... (64 blocks of 4 KiB)`) | passed |
| `aarch64-net-test` | passed | passed |
| `aarch64-pages-test` | passed | passed |
| `aarch64-bigmem-test` | passed, before the layout and batch changes | passed |

The 16 KiB keys, swap, heapswap, thread and net runs came before the reclaim/swapd batch change. At 16 KiB that change moves 16 pages a go where it moved 64, and swapd writes 16 where it wrote 64.

4 KiB, after every change: `aarch64-test` passed (all its boots, the pages-16k and pages-64k kernels among them). `aarch64-swap-test` passed (`40960 pages ... in 14928 ticks`, then `14236`). `aarch64-heapswap-test`, `aarch64-keys-test` and `aarch64-pages-test` passed. `boot64-test` passed (smp64 and the BIOS typed session among its boots).

Failed runs on the way, each a bug above: 16 KiB keys (1, 2), swap (4), heapswap (5, 6, 7), pages (13, then 8 twice: code not shared, then the child's writable count with the bigger cow data). 64 KiB keys (3, then 9), swap (12, then the slow run in 12's proof), heapswap (12), pages (13). The first `boot64-test` stopped in the build: this new worktree had no `host-tools/llvm-23.1.5` (`llvm-objcopy: No such file or directory`). It was linked to TheTaaJ-night's, as the other worktrees do, and run again. Until then this tree's C was compiled by the LLVM 18.1.3 on PATH.

After the layout change (MaK-WSL, one at a time under the lock, 4 KiB pages): `aarch64-imaged-test`, `aarch64-clang-test` and `aarch64-llvm-test` passed.

`aarch64-self-build-plan-test` passed (242 files the same, byte for byte), after a clean rebuild of this tree's AArch64 outputs. Its two runs before failed on stale outputs, not on the new layout. The first stopped at `libtaaj_audited.a`. Then `build/c`, `build/cxx`, `build/tcc` and `build/crypto-c` were deleted and rebuilt with LLVM 23.1.5, and the second found 52 of 242 files different: 202 Rust programs (devsign 217896 bytes against the plan's 204904), the libc crate's `libc.a`, `build/c-aarch64/libc.a`, the C programs, and the kernel, Image and disk that hold them. Make's side of the comparison was old. Its Rust programs and the libc crate dated from 00:10, linked against the crypto C that the LLVM 18 on PATH had compiled. `build/c-aarch64/libc.a` dated from the day before. The new `libtaaj_audited.a` was from 06:54. `llvm-readelf -l` gave both builds the same layout (code at 0x400190, the same file offsets and 4 KiB alignment); only the code's size differed. So the plan and the linker scripts agreed. Make did not relink because cargo does not track the archive. The Makefile touches `crypto/src/audited.rs` when the archive changes, but only if the archive was there before, and here it had been deleted by hand. `user/target/aarch64-unknown-none`, `libc/target/aarch64-unknown-none` and `build/c-aarch64` were deleted, `make self-build-reference-aarch64` rebuilt them, and the test passed. Lesson: after deleting `build/crypto-c` (as when this tree's compiler changed), delete the Rust programs' targets too.

Host:
- `kernel/abi`: `cargo test`: 104 pass. With the mutation above, 103 pass and 1 fails. clippy: nothing on the changed lines.
- `kernel/kernel64`: `cargo test --lib --target x86_64-unknown-linux-gnu`: 762 pass, 3 ignored.
- `make user64`, `make user-aarch64`, `make cprogs-aarch64`: built, no warning (threadcheck's one, an `unsafe` not needed, removed).
- pages.c: `clang --target=aarch64-unknown-none-elf ... -Wall -Wextra -Werror -fsyntax-only`: clean.
- `tools/lanes-check.py`: passes.
- `llvm-readelf -l` of primes and the shell after the layout change: quoted in bug 8.

`aarch64-keys-test` needs `build/c/host-cprimes`, which only `cprogs64` builds. It was built by hand from the Makefile's line. This is a missing prerequisite of the target, left as it is.

## Testing note

- `make aarch64-keys-test A64_PAGES=16k` (or `64k`), and the same for any AArch64 test. The logs are the usual ones (`build/aarch64/keys.log`, ...), so run one page size at a time. The 16 KiB and 64 KiB images are `build/aarch64/Image-pages-16k` and `-64k`.
- The AArch64 programs' layout changed (user.ld, cxx.ld). Everything that links AArch64 programs uses those scripts (the Makefile, Cargo, put-llvm.sh, clang-test.sh), so the host's and TheTaaJ's builds still agree. `aarch64-imaged-test`, `aarch64-clang-test`, `aarch64-llvm-test` and `aarch64-self-build-plan-test` were run after it and passed (see Tests). `aarch64-self-build-test` and `aarch64-self-build-again-test` were not run.
- By hand on a 64 KiB kernel (`make run-aarch64 A64_PAGES=64k`: its cortex-a72 has the 64 KiB granule): `mem` shows the machine's memory, and `run broken` says `broken was killed by the kernel`.
- Watch for: a program's memory at the start a little higher at 64 KiB (its stack, data and page tables in 64 KiB pieces: `mem` after boot says 72 MiB used, 42 at 4 KiB).

## Refreshed onto main (2026-12-26, main 831046758)

Merged TheTaaJ's main (831046758, night-r5-1) into this branch, and the kernel's main as TheTaaJ's main points at it (TheKernel e5ffca9) into k161-pagesize-2's kernel, on MaK-WSL, so the coming stack test meets fewer conflicts.

- **Conflicts.**
  - TheKernel `kernel64/src/reclaim.rs`: this branch made `BATCH` and `ABOVE` bytes in the kernel's pages (`pages_of`); main (swap-restart-1, swap-stall-1) moved the aim into `memory::reclaim_level`, with its own `ABOVE = 256` pages, and left `BATCH = 64`. Kept: `BATCH = pages_of(256 << 10)` and `pages_of` in reclaim.rs; reclaim.rs's own `ABOVE` dropped (main's `reclaim_level::wanted` is the one used); `reclaim_level::ABOVE` made 1 MiB in pages (256 at 4 KiB as main had it, 64 at 16 KiB, 16 at 64 KiB), so this branch's intent - not 16 MiB above the swap level at 64 KiB - holds in main's arithmetic. reclaim_level's host tests are written in `ABOVE` and pass unchanged.
  - TheKernel `kernel64/scripts/swap-test.sh`: this branch's `SWAP_PAGES` (pages counted at `PAGE_KIB`) and main's check that a swapcheck ended by memd is said so (swap-restart-1). Both kept: main's block, with both swapcheck counts at `$SWAP_PAGES`.
  - TheTaaJ `user/src/bin/heapswap.rs`: both sides fixed the same "129 of 128" (the reader's stack page given back at its join) - this branch as `before_discard`, main (k92-discard-1) as `kept`. Main's kept, the duplicate dropped. The rest of this branch's heapswap changes (a STORE no larger than `MESSAGE_MAX`, `page_size()` steps) merged cleanly.
  - TheTaaJ: the kernel pointer, to the merged kernel. No call numbers added by this branch; `call::LAST` stays main's 107.
- **Host tests after the merge:** abi 104 passed; kernel64 `cargo test --lib --target x86_64-unknown-linux-gnu` 768 passed, 3 ignored, 0 failed.
- **Builds:** `make user64 kernel64 iso64 cprogs64 libc64 user-aarch64 cprogs-aarch64 kernel-aarch64`, and `kernel-aarch64` with `A64_PAGES=16k` and `64k`: no new warnings (AArch64 user outputs deleted and rebuilt first).
- **Boots** (each under the test lock): `aarch64-test` passed (4 KiB, its pages-16k and pages-64k kernels among its boots); `aarch64-heapswap-test` passed; `aarch64-swap-test A64_PAGES=16k` passed (10240 pages, twice, 4794 and 5339 ticks); `aarch64-swap-test A64_PAGES=64k` passed (2560 pages, twice, 7675 and 7536 ticks); `boot64-test` passed.
