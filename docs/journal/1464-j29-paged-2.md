# J29: linked programs and their big libraries paged in from their packages (j29-paged-2)

*Journal entry · TheJat-WSL, 2026-12-25. On j29-paged-1 (TheTaaJ de003d25b, TheKernel 7e95374). TheKernel j29-paged-2 (memory_object.rs: mixed objects; process.rs: the loader; memory/filepages.rs; ipc.rs; scripts/dynpaged-test.sh). TheTaaJ j29-paged-2: imaged (link.rs, share.rs), packagefs (packages.rs) and fileserver's packages::Holds, serve.rs's MAP, libbig.c and dynbig.c, the Makefile.*

## Why

j29-paged-1 paged static programs from their files. A linked program was still whole: imaged links it ahead of time (K216) and composes its image of the libraries' pages, and every library it reads it reads whole from packagefs, hashes, and keeps in a sealed copy. A program linked with a big library paid the whole library at its first start, and kept its bytes in memory for as long as imaged kept the library. This branch pages a big library's read-only pages from its package, as j29-paged-1 pages a program's from its file: only the pages that relocations write are copied. A library below the threshold works as before. The snapshot rule holds for libraries too: a program running from a library that `pkg add` replaces keeps the old bytes.

## How it works

**A mixed object (the kernel).** MEMORY_COMPOSE of pieces where any piece is a clean paged object (or an alias of one) now gives a mixed object (`MemoryObject::mixed_of`), not an error:
- Its pages are in `mixed: Vec<Piece>` (`at`, `pages`, `first`, `part`). A clean piece is read through its paged object, a plain piece through its sealed frames. It has no frames of its own, and is sealed from birth.
- Each piece is checked: a clean piece lies inside its object's pages. A plain piece is sealed, owned, not paged, not mixed, not cached, and inside its frames. No piece is empty.
- It can only be started as a program. MEMORY_MAP, DMA, `copy_object`, `mark_linked`, `copy()` and composing it again all refuse it. `alias()` is never a mixed object.
- `read_paged` reads a mixed object piece by piece (`read_mixed`), so `elf::Source`, the headers' reads and PROCESS_IMAGE work as for a clean object.

**The loader** (process.rs `load_from`, `plan_paged`, `plan_file_page`):
- An image that is mixed is planned like a clean one (`PlanFrom::Mixed`). A whole read-only page is asked of its piece (`piece_page`). A clean piece's page is noted for its first touch as a page of that object: `FileRange` and `FilePage` now carry the index of their object, and `FilePages.objects` is a list (the program's file first, then each library object as it is first met). A plain piece's frame is mapped shared, not OWNED (`Planned::Shared`), as a sealed file's whole pages always were.
- Pages that relocations or RELRO write, writable segments and partial pages are read and prepared as before.
- `mapped_at` is noted for each (object, base), so an eviction takes a page out of the program's tables for the right object (`take_out_paged`: `which(object)` and `FileRanges::holds(which, ...)`). All the objects are let go at the program's end (`thread_reaped`), as before.

**imaged.**
- `read_library`, for a library with a signed hash in packagefs and past `PAGED_MIN` (4 MiB), asks packagefs for a clean paged object of it (`paged_library`: STAT, then MAP with MAP_PAGED, one byte more than STAT said) and maps it read-only. It does not hash the bytes, because that would read them all. packagefs reads a held file only from its package as it checked it (below).
- A paged library is kept like any library (`Kept::paged`), but it is not counted against `LIBRARY_BYTES`: the kernel gives its pages back first when memory runs low. When a paged library of the same name is read again with another hash, the older one is put out, and at most `PAGED_KEPT` (8) are kept.
- `link.rs` `link_paged`: for a paged object, a read-only segment congruent with its file modulo the page size keeps its whole interior pages as zeroes in the linked bytes (`Skipped`), and copies only its head and tail. A relocation or an init/fini array written into a skipped page fills that page from the file first (`unskip`), and that page is then the image's own. `Image::from_files` lists the runs that stayed skipped (`left_out`).
- `share.rs` `mark_files` marks those pages `Page::File`. `composed` makes them pieces of the library's paged object, and the log line says "N paged from their files".
- A program file past PAGED_MIN is composed from its own file the same way (`Source::File(0)`), unhashed and not kept.
- If composing a paged link fails, imaged links again without paging and composes as before, or makes a sealed copy.
- A composed image's handle has only the rights its pieces' handles had. A paged library's handle has no WRITE, so the copy imaged keeps asks for `IMAGE_RIGHTS` less what the handle lacks (`image_rights`; bug 1).

**packagefs: the snapshot.** packagefs keeps no copies (`shares_maps` false). It now says `holds_files`, and serve.rs answers its MAP_PAGED of a big file, and only that: a MAP without MAP_PAGED is NotPermitted, a small file is BadRequest, and a failed paged MAP is never answered with a copy.
- A hold (`Live::hold_file`) is the package file's open handle (`Arc<File>`, which follows `pkg add`'s rename), the file's place in it (`PackageStore::place`), and the package's (size, stamp) when packagefs checked its signature and hashes.
- Each read of a hold (fileserver's `packages::Holds::read`) first checks that the package is unchanged (`stat_timed` against the checked size and stamp). If it changed, the read fails with DiskError, which the pager turns into `memory_lose`: the program touching it is ended, never given unchecked bytes.
- `pkg add` of a new version writes a new package file. The old one stays open in the hold, so a program running from the old library keeps reading the old version.
- serve.rs does not keep a paged-only store's objects in its map cache. A package change is a new tree, which the cache never hears of, so a kept object would hold the old version for nobody (bug 2). imaged keeps what it uses.

## Bugs

1. **A linked image composed from a paged library was never kept.**
   - *Evidence:* the second `dynbig` in the first passing boot was linked again ("the second dynbig was not started from the image kept").
   - *Cause:* imaged kept its copy of the image's handle with `IMAGE_RIGHTS` (all but WRITE). MEMORY_COMPOSE gives no right that a piece's handle lacks, and packagefs's handle to the library carries only READ, DUPLICATE and TRANSFER. The duplicate was refused, so the image was not kept.
   - *Fix:* `image_rights(handle)`: IMAGE_RIGHTS less what the handle lacks (`taaj::rights_of`).
   - *Proof:* dynpaged64-test's second run says "from its kept image".
2. **packagefs would have kept every paged object it made.**
   - *Evidence:* found by reading. The map cache forgets an object when the store says its file changed, but packagefs's changes are whole new trees and send nothing.
   - *Fix:* a paged-only store's objects are not cached.
   - *Proof:* boot mutant 3 (cache them again): packagefs never says the old library's object was let go, and dynpaged64-test fails.
3. **The boot test passed without the snapshot.**
   - *Evidence:* found by reading the test's page arithmetic. In the first form of the test, the timed runs read the marker, and the waiting run shared their object. So the marker's page was already in memory before the upgrade: the waiting run never asked packagefs for anything after it.
   - *Fix:* the timed runs are `dynbig time`, which leaves the marker out. `big_check` skips the marker's page and the 15 pages before it, whose FILL would read it ahead. After the upgrade, `dynbig wait` reads the marker and every 37th page 18 pages on from the others' pages: pages nobody read before, each a FILL from the held old package.
   - *Proof:* boot mutant 4 (the pager reads the live tree, not the hold) fails dynpaged64-test with "did not keep the first libbig.so".
4. **The test's let-go check was flaky on x86_64, and the cause was my mutant runner.**
   - *Evidence:* after a set of boot mutants, every dynpaged64-test lacked packagefs's "let go" line. This held even after `service kill imaged`, and even though `ps` showed nothing left of the programs.
   - *Cause:* the runner restored each mutated file from a copy older than the mutant's build. make and cargo saw nothing newer, so the last mutant (bug 2's fix removed) stayed in the built packagefs.
   - *Fix:* the runner touches the file it restores. Every file a mutant touched was touched and rebuilt, and the earlier boot mutants were run again.
   - *Proof:* dynpaged64-test passes and says the old object was let go: 63 of 1538 pages asked for, 915 read ahead.

## Tests, mutants

**Host:**
- kernel64 `cargo test --lib` (x86_64 Linux): 773 passed. Among them is filepages's `pieces_of_two_objects_stay_apart`; the existing tests now give objects.
- servicefile: passes (no manifest changed).
- fileserver: 249 passed, with `a_held_file_reads_from_its_place_in_its_package` (reads bounded by the file, a changed package refused, a short read an error).
- taajfs: 419 passed.
- `make libc-test`, which builds imaged's link.rs, share.rs, plan and cache tests with rustc:
  - link.rs: 27 passed. New: `paged_on` for x86_64 and AArch64, `a_page_written_into_is_filled_from_its_file_first` and `pages_filled_are_not_left_out`.
  - share.rs: 34 passed. New: `pages_left_out_are_their_files_and_run_on`.

**Hand mutants, each applied alone and restored:**
- Host, 11:
  - packages::Holds: the unchanged check in `read`, the unchanged check in `hold`, the read bounded by the file, a short read taken as the end, `place` one byte long.
  - link.rs: the skipped segment's tail not copied, `unskip`'s fill turned off, `left_out` not leaving out the filled pages.
  - share.rs: `mark_files` with every page the run's first.
  - filepages.rs: a range joined across objects, `holds` without the object.
- All 11 are killed. Two survived at first (`unskip` off, `left_out` ignoring `filled`), because the test library's table was zeroes, exactly what a skipped page holds. They are killed by a table of 0x5a bytes and by `pages_filled_are_not_left_out`.

**Boot mutants (dynpaged64-test):**
1. `piece_page` gives every page of a piece its first page.
2. imaged gives the linker a paged library's bytes, so nothing is skipped.
3. A paged-only store's objects are cached (bug 2).
4. The pager reads the live tree, not the hold (bug 3).

- All four are killed: 1 "did not read libbig.so right"; 2 "all read" (every page of the library read ahead); 3 "packages did not say" (the old object never let go); 4 "did not keep the first libbig.so".
- A first run of 2 and 3 went through a build that still held mutant 1 (bug 4). Both were run again, alone, on rebuilt code.

## Measured

dynpaged64-test's x86_64 boot: KVM, `TAAJ_CPU=host`, 512 MiB, two boots each way. dynbig is linked with libbig.so (6 MiB, 1538 pages) and libc.so, and reads every 37th page of the table (41 pages). "Whole" is the same boot with `paged_library` turned off in a local build (not committed), which is exactly the path before this branch: the library read whole from packagefs, hashed, and kept in a sealed copy.

| | whole (boot 1, 2) | paged (boot 1, 2) |
|---|---|---|
| first start: imaged's link | 61.0, 70.3 ms | 26.6, 24.2 ms |
| first start: dynbig's reading of 41 pages | 0.27, 0.02 ms | 16.7, 11.0 ms |
| first start: the shell's `time` | 0.07, 0.08 s | 0.05, 0.05 s |
| second start (the image kept): imaged | 0.14, 0.13 ms | 0.12, 0.11 ms |
| second start: reading | 0.06, 0.09 ms | 0.10, 0.05 ms |
| link again after `pkg add` | 49.3, 44.6 ms | 8.9, 8.6 ms |
| library bytes imaged holds | 6 MiB (sealed copy) | none counted; the pages touched |

- The first link is 2.5 times faster paged: imaged no longer reads and hashes 6 MiB, and composes 1537 pages from the library's object instead of copying them. The first reading pays for it with 41 FILLs (0.3 to 0.4 ms each, packagefs reading 16 pages from the package file each time). The first start as a whole is about a third faster. Linking again after the upgrade (libc.so kept, libbig.so new) is 5 times faster.
- Pages asked versus file pages: the first version's object let go with 63 of its 1538 pages asked for and 915 read ahead (64%). That covers both timed runs, the waiting run's first half, and the marker and second half after the upgrade, of a test that reads every 37th page. The whole path reads all 1538 at the link.
- Second starts are the same both ways: the kept image's pages are in memory.
- On AArch64 (TCG, two CPUs, not timed against whole): the first reading took 480 ms and the second 0.4 ms. After the upgrade, the new start's reading took 227 ms and the waiting one's 109 ms. The same pages were asked for: 63 and 915 read ahead, of 1538.

## Not done

- **dlopen (late) libraries** are still read whole. `mark_linked` refuses paged objects, and a late image must be frames only.
- **A mixed image cannot be mapped**, so nothing can map a running linked program's `image_object` (a debugger reading its image) when a library in it is paged. Reading through PROCESS_IMAGE works.
- **A big linked program file** is composed from its own file (`Source::File(0)`) by the same code, but no boot test has one past 4 MiB. dynbig is small; only its library is big.
- **A package written in place**, rather than replaced by `pkg add`'s new file, does not keep the old version: the next read finds it changed, and the program is ended (`memory_lose`), never given other bytes.
- **A packagefs restart**, like j29-paged-1's fs restart, ends a program that touches a page not read yet: its pager is gone.
- libc's dynamic.rs and ld.so's search are unchanged. A found library's pages are only mapped differently.

## Testing note

**Boots, each passed on this branch** (x86_64 under KVM, AArch64 under TCG):
- dynpaged64-test and aarch64-dynpaged-test: the new test (added to test64's list).
- imaged64-test, paged64-test, quickboot64-test.
- aarch64-test, aarch64-imaged-test, aarch64-paged-test.
- The last code change (link.rs's `left_out` moved out, dynbig's `time`, the test's page arithmetic) came before the final dynpaged64-test, imaged64-test, aarch64-dynpaged-test and aarch64-imaged-test. paged64-test and quickboot64-test also ran after `left_out`. aarch64-test and aarch64-paged-test ran before it.

**Kernel check builds:** loongarch64 checks clean (`cargo check`). riscv64imac fails only on the embedded user programs, which are not built for it (71 "couldn't read" errors, nothing else).

**What to try by hand:**
1. `with programs dynbig` twice: the first start's `[imaged] linked /dynbig ... N paged from their files, kept`, the second's "from its kept image", and "marker 1 ... 0 words wrong" each time.
2. `with programs sh -c 'dynbig wait upgraded & pkg add /bigso-2.0.0.pkg; read go; dynbig; echo yes > upgraded; wait'` (dynpaged-test's disk): marker 2 for the new start, then marker 1 for the waiting one. Then a `[packages] /lib/libbig.so: its paged object let go` line with fewer pages asked plus read ahead than it has.

Automated: `make dynpaged64-test`, `make aarch64-dynpaged-test`, and the boots above.
