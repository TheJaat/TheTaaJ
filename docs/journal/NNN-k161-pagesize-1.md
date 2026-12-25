# k161-pagesize-1 (K161): one source for the page size, and the page 4096s that crept back

*Journal entry · MaK-WSL, 2026-12-24. On night-r5-1; TheKernel at k161-pagesize-1 (ed37254: abi and one assert). TheTaaJ: kernel/abi (`PAGE_SIZE_MAX`, `page_size_from`), user/src/lib.rs (`taaj::page_size`), libc/src/system.rs (setrlimit), devices/src/lib.rs (`in_pages_of`), user/src/bin/init.rs, gdbremote (`Debugee::page_size`), user/src/bin/debugserver.rs, user/src/device.rs, and the test programs bigobj, memuser, stepcheck, ipcbench, edu, heapswap, heapswapc. No .service, .manifest or protocol change.*

## Why

K161's foundation is already built (entries 306 and 350): the kernel answers `call::PAGE_SIZE` (63), `taaj::page_size()` asks it once, libc's `sysconf(_SC_PAGESIZE)`, `getpagesize()` and `AT_PAGESZ` read that, and `abi::PAGE_SIZE` is gone for `abi::PAGE_SIZE_MIN`. The shell's last two 4096s are k161-2 (on its own branch, in m9-1; not redone here).

Code written since entry 306 brought page 4096s back. A sweep of `user/`, `libc/` and the crates the services are made of (every `4096`, `0x1000`, `4095`, `0xfff`, `<< 12` and `>> 12`) found these that mean the machine's page:

- **libc's `setrlimit(RLIMIT_AS/RLIMIT_DATA)`** floored the limit at 4096 bytes, "at least one page". The kernel counts the limit in its pages, rounded down: with 16 KiB pages a small limit became **no page at all**, and the program could touch nothing more. A real bug at 16 and 64 KiB.
- **init's DMA memory** for every driver: the device table (`devices::DRIVERS`, the `*_PAGES` constants) is worked out in 4 KiB pages when built, and init asked the kernel for that many of the **machine's** pages - four times the memory at 16 KiB, sixteen at 64 KiB, all of it contiguous.
- **debugserver's `qMemoryRegionInfo`** probed and answered unknown regions in 4 KiB pages (gdbremote's `PAGE`).
- A driver's start-up line printed "the page" of its registers as `& !0xFFF`.
- Test programs touched or checked "every page" in 4 KiB steps: bigobj, memuser, heapswap, heapswapc; stepcheck checked the load bias was a multiple of 4096; ipcbench reserved and protected 4096 bytes as "a page"; edu made a 4096-byte object as "a page".

And there was no check on what the kernel answers: `taaj::page_size` took any number but an error.

## What changed

- **abi (TheKernel):**
  - `PAGE_SIZE_MAX` (64 KiB): the largest page of any CPU TheTaaJ runs on (AArch64's 64 KiB granule).
  - `page_size_from(raw)`: what a program takes from `PAGE_SIZE`'s raw answer - the kernel's if it is a power of two from `PAGE_SIZE_MIN` to `PAGE_SIZE_MAX`, else `PAGE_SIZE_MIN` (a kernel older than the call says UnknownCall). One place reads the answer, so sysconf, getpagesize, AT_PAGESZ and every rounding agree, and no mask of `size - 1` is ever made from 0 or from a size no page can be.
  - The kernel's compile-time check of its `PAGE_SIZE` now includes `<= abi::PAGE_SIZE_MAX`: a bigger kernel page would otherwise be read by every program as 4 KiB.
- **`taaj::page_size()`** uses `abi::page_size_from`. Unchanged otherwise: asked once, remembered.
- **libc `setrlimit`:** the floor is `page_size()`, not 4096.
- **devices `in_pages_of(min_pages, page_size)`:** the tables' 4 KiB pages as the machine's pages, rounded up. The tables stay in 4 KiB units (their layouts are known when built; the drivers lay out their memory in bytes and read `dma_size`). **init** converts in `device_dma_pages`, the one place DMA memory is asked for by the table. At 4 KiB the number is the same.
- **gdbremote `Debugee::page_size()`** (default 4096, the old `PAGE`): what an unknown region is probed and answered in; a size that is no power of two is not taken. **debugserver** says `taaj::page_size()`.
- `user/src/device.rs`: the register page in the start-up line masked with the page size.
- Test programs: `taaj::page_size()` (or `sysconf(_SC_PAGESIZE)` in heapswapc.c) where they meant a page.

At 4 KiB every one of these computes what it computed before.

## Every kind of 4096 kept, and why

Each of these was read and left, because it is not the machine's page:

- **Buffers and lengths:** read and write buffers (tcpecho, tcpsend, mail, net6check, tlsserve, tlsget, tls_trust, sh_system, term's EARLY, cmem, tail, find, tar, awk, sed), `BUFSIZ`, `TAAJ_BUFSIZ`, wide.c's ROOM, debugserver's CHUNK, pkg's and logind's read limits, fscpu's and fscheck's file sizes, ipcbench's message sizes.
- **Path and name limits:** `PATH_MAX` 4096 (limits.h, and imaged.rs's 4095), `FILENAME_MAX`, `XATTR_LIST_MAX`, fs_query's path, `_POSIX_ARG_MAX`, sysconf's `ARG_MAX`, `MINSIGSTKSZ`, `DEBUG_WRITE_MAX`, fileserver view's `PRIVATE_BYTES`.
- **I/O block size:** `st_blksize` 4096 (status.rs, sys/stat.h): the file service's preferred transfer, not memory.
- **Flags that happen to be 0x1000:** `AT_EMPTY_PATH`, `RTLD_NODELETE`.
- **Device units, set by the device or its specification:** virtio's legacy `QUEUE_PFN` (always 4 KiB units on PCI), virtio-mmio's `GUEST_PAGE_SIZE`/`QUEUE_ALIGN` (blk, nic, hid: the driver says 4096 and uses 4096, which the device then takes - consistent at any CPU page), NVMe's `PAGE` (the MPS it programs), xHCI's, e1000's, rtl8168's, hda's and virtio's own `PAGE`, i2chid's BAR size check, the DMA layout offsets in gpu (`COMMAND_AREA`), vsound (`TX_AT`) and vconsole (`QUEUE_AREA`) - offsets inside the driver's own DMA memory, which is at least that size at any page.
- **Compile-time units:** the device table's `*_PAGES` (4 KiB units, converted by init: above), `abi::PAGE_SIZE_MIN` uses (what must fit in one page when built), fileserver's `MAP_ALIGN` (the protocol's offset unit: the smallest page, of which every machine's is a multiple).
- **File formats:** imaged's linked-image layout (`link.rs` `PAGE`: file offsets, with libraries already `SPACING` = 64 KiB apart so no two share a page of any size), hibernate's record `PAGE` (the image format; a kernel with bigger pages needs a new format version, not a run-time number), imaged's `TAAJ_SHARE_PAGE` default (an ignored host measurement, set by the one measuring).
- **Alignments and sizes asked for, not pages:** heapcheck's 4096-aligned type (the allocator must honour that alignment at any page size), clib.c's `posix_memalign(4096)`, its `mlock` wrap-around address, its `mmap`/`munmap` lengths of 4096 (any length is allowed; the mapping is whole pages), fileserver's shm fallback for a page size that is no power of two, the escape fuzzers' `memory_create(4096)` (any small object: the kernel rounds up), calcsrv's `SysShmCreate(4096)`.
- **threadcheck's COW pages:** a static of 64 4-KiB-aligned 4096-byte blocks. With 16 KiB pages four blocks share a page and the first write to each page still makes its copy; the test holds, its message's "64 pages" is then 16. Making it the largest page would put 4 MiB in every threadcheck file; left.
- **Not about memory at all:** random-number shifts (`>> 12` in fuzz, race, escape fuzzers), fuzz's low unmapped addresses `0x1000 * n`, stepcheck's `HELD_BACK`, math.c's mantissa shifts, `HWCAP_ASIMDRDM`, test fixtures' addresses in symbols.rs, loaded.rs, imaged.rs and named.rs, heapswap's 4096 slots, fuzz's one-in-4096 odds, bochs's 4095 pixels, browse's image limits, swapd's 4096 port keys, `ZONE_TRANSITIONS`.

## What is left for the next step

- The crates' host tests that build 4 KiB pages into their pretend memory (usb, nvme, ahci simulators; heap's alignment tests): right for the devices' own page units.
- threadcheck's COW blocks (above), if a test at 16/64 KiB should count real pages.
- A boot with 16 and 64 KiB pages (`aarch64` with `pages-16k`/`pages-64k`, entry 350) after these: setrlimit with a small limit, the drivers' DMA memory, and debugserver's regions are what changed there.

## Bugs

1. **setrlimit's small limit was no page at 16 or 64 KiB.**
   - Evidence: libc/src/system.rs, `taaj::memory_limit(wanted.current.max(4096))`; the kernel's `memory_limit` sets `lower_limit(bytes / PAGE_SIZE)` (kernel64/src/process.rs) - 4096 / 16384 = 0 pages.
   - Cause: the floor was written as 4 KiB, the page of both CPUs when it was written.
   - Fix: `max(page_size())`.
   - Proof: by reading only (it runs only on TheTaaJ; libc's Rust is not host-tested, `test = false`). At 4 KiB the value is the same.
2. **init gave each driver 4 or 16 times its DMA memory with bigger pages.**
   - Evidence: `devices::BLK_DMA_PAGES` is 265 pages of 4 KiB (1060 KiB); init passed 265 to `device::dma`, which the kernel takes as its own pages: 4240 KiB contiguous at 16 KiB, 16960 KiB at 64 KiB.
   - Cause: the tables' unit was never written down, and init read it as the machine's.
   - Fix: `devices::in_pages_of`, used by init; the unit is written on `Driver::dma_pages`.
   - Proof: `dma_pages_in_the_machines_pages`: for every row, the same number at 4 KiB, and at 16 and 64 KiB enough bytes and not a page more.

## Tests

Run (on the host, during a full test on this machine, each under `nice` with one job):

- `kernel/abi`: `cargo test`: 104 pass, 1 new (`page_size_tests::the_kernels_answer_or_the_smallest`: 4, 16 and 64 KiB taken; UnknownCall, an error, 0, 1, 2048, 4097, 12 KiB, 128 KiB, 2^40 and 2^63-1 give 4096).
- `devices`: `cargo test`: 171 pass, 1 new (`dma_pages_in_the_machines_pages`).
- `gdbremote`: `cargo test`: 27 + 1 pass; `what_lldb_asks_beyond_gdb` gained the 16 KiB probe and the size that is no power of two.
- `kernel/kernel64`: `cargo test --lib` on the host: 762 pass, 3 ignored, no warning (the kernel's change is one compile-time check).
- `make user64` and `make user-aarch64`: built, no warning.
- heapswapc.c: compiled (`clang -fsyntax-only -Wall -Wextra` against libc/include), no warning.
- clippy: nothing on a changed line (abi, devices, gdbremote on the host; user's lib and the changed programs on x86-64). Its two suggestions on new lines were taken: `RangeInclusive::contains` in abi, `is_multiple_of` in stepcheck (checked again with clippy after; `make user64`/`user-aarch64` ran before that one-line change).
- `tools/lanes-check.py`: passes.
- Not run: any boot; libc's Rust half has no host tests (`test = false`), so setrlimit's fix is proved by reading only.

## Testing note

**Not booted.** At 4 KiB every changed line computes what it did, so the x86-64 and AArch64 boots should be as before.
- Boot tests that run the changed code: `make test64` as a whole; in particular `boot64-test` and `aarch64-test` (init's DMA memory for every driver; the boot's self-test runs stepcheck), `debugserver64-test` (qMemoryRegionInfo), `heapswap64-test` and `aarch64-heapswap-test` (heapswap, heapswapc), `bigmem64-test` and `aarch64-bigmem-test` (bigobj), `memmanager64-test` (memuser), `ipcbench64-test`, `iommu64-test` (edu), `imaged64-test` (runs clib: setrlimit's floor).
- The AArch64 boots with `pages-16k` and `pages-64k` (entry 350) are where the fixes show.
