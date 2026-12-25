# J29 part 2 and J79: programs and mmap paged in from their files, the file kept for them when written (j29-paged-1)

*Journal entry · TheJat-WSL, 2026-12-25. From origin/main (831046758), TheKernel e5ffca9. TheKernel j29-paged-1 (abi, elf.rs, ipc.rs, memory/filepages.rs, memory_object.rs, process.rs, the four CPUs' fault entries, scripts/paged-test.sh). TheTaaJ j29-paged-1: taajfs (holds), fileserver (MAP_PAGED, the store's holds, the map cache), serve.rs (the pager), taaj::images, files.rs, libc's mmap, pagedcheck, pagedprog, mmappaged, the Makefile. Planned in j29-seal-1's entry; the user's decision for a file written while a program runs from it: a snapshot.*

## Why

A program was loaded whole before its first instruction: every page of a 178 MB rustc read by the file service or by its starter, though `rustc -vV` touches a small part of it. J29's second half (pages read only when first touched) and J79's leftover ("pages filled as they are touched") are the same work. j29-seal-1 wrote down what stood in the way: the kernel never maps a program's pages from a paged object, a paged page is never executable, a paged object cannot be sealed, and a file may change under the program.

## How it works

**A clean paged object** (`abi::pager::CLEAN`, MEMORY_PAGED's new flag, alone):
- It is the file's bytes as they were when it was made. It is sealed from birth (`writers = SEALED`), so nobody can map it writable.
- Its pages are counted against nobody. Reclaim (K89) gives them back first, since they are clean, and they are asked for again when touched. Charging them to the file service would have grown its count with every program run, and refused touchers at its limit.
- The pager's handle is weak, like swap's (`held_as`: no READ gives `PagerMemory`). The object dies when the last program or handle lets go; the kernel then closes its end of the pager channel, and the pager hears it.

**An alias.** MEMORY_COMPOSE of one whole clean object gives an alias: no frames of its own, the clean object as its one part, and the composer as its maker. That keeps the spawner's priority and memory limit for the program, as spawn-5's composed copies do.
- `pager()` of an alias answers the inner object's `Paged`. So every existing "refused for a paged object" check (DMA, devices, memory_read/write's copies, `mark_linked`) covers aliases too.
- MEMORY_MAP of an alias maps the inner object. Eviction bookkeeping (`mapped_at`, `take_out_paged`) then matches by `Arc` identity.

**The loader** (process.rs `load_from`, `plan_paged`):
- For an image whose object is clean or an alias, a whole read-only file page is noted in `FileRanges` (memory/filepages.rs, sorted, merged runs) and left unmapped. "Read-only" means not writable, or in RELRO.
- Everything else is prepared before any lock is taken, because reading may wait on the pager: pages that relocations or RELRO write, writable segments, and partial pages. Each is read through `PagedFile` (`read_paged`: each page asked of the pager, waited for), fixed up, told to the instruction cache if executable, and mapped from the prepared frame (`map_page`'s new `ready`).
- .bss stays spawn-4's zero fill. A page that cannot be read refuses the start (`LoadError::Unread`).
- The process notes the object (`FilePages`) and `mapped_at` for each base. An eviction then takes a file page out of its tables as out of any mapping's: `take_out_paged`, when no mapping covers the page, checks the object and `FileRanges::holds`. The object is let go when the last thread ends (`last_thread_gone`), with the mappings.

**First touch** (`file_fault`):
- A read or an instruction fetch at a file page maps the object's frame if it is there (`file_page_now`, under the pages' lock: executable where the segment is, `mmu::code_written` first; never writable, never OWNED).
- Otherwise it asks the pager and waits (`wait_for_page`, paged_fault's own tail moved out unchanged).
- A write is the program's fault. A debugger's write maps the page first and then copies it, as for any shared page (`debug_memory`).
- Instruction fetches reach it through `fetch_in`, on all four CPUs (x86_64's `idt.rs`, AArch64's `vectors.rs`, RISC-V's and LoongArch's `traps.rs`). Until now a fetch that found no page was always a fault: only file pages are filled for one, so anything else still ends the program.
- `user_pages` and `user_page` bring file pages in first for system calls that read them (`Refused::Paged`).

**The snapshot (TaajFS).** `Volume::hold_file(path)` notes the file as it is now (its `FileInfo`) and every block it reaches: inode, index blocks with their copies, and data. This is in memory; nothing is written.
- While a hold lasts, a block that only it reaches stays used in memory (`retained`). `update_free_map`, `rebuild_free_map` and the commit that writes the map each mark held blocks used again (`keep_held`).
- The map on the disk always has them free. A machine that stops while a program runs leaks nothing, and the volume checks clean.
- `read_held` reads by the held `FileInfo` (`read_file`, no access time). `release_hold` frees what only that hold kept.
- Shrinking is refused while anything is held (`Error::Held`, Busy to clients), since a move would not follow held blocks. Growing is allowed.

**The file service** (MAP with `MAP_PAGED`, J79's protocol):
- For a file past `PAGED_MIN` (one MAP, 4 MiB) on a store that can hold files, the answer is a clean paged object of the bytes asked for, up to `PAGED_MAX` in one MAP.
- The store holds the file (`Store::hold_file`: DiskStore's live tree only; every other store says NotPermitted, and MAP goes on as before). Each object gets its own pager channel, bound under a new port kind `PAGER` (10, added to the key list).
- A FILL is read from the held version, together with up to 15 following pages not given yet (`READ_AHEAD`), in one read, and handed over with `memory_supply`. A held read that fails is `memory_lose`, so the toucher is ended rather than left waiting.
- The object is kept in the map cache like a copy (`insert_paged`: one of ENTRIES_MAX, counted as no bytes). A change to the file forgets it, as before. When the kernel closes the channel, the pager is let go with its hold, and the service says how many pages were asked for and read ahead: the boot test counts those.
- A refusal of a paged MAP past MAP_MAX is TooBig, not NotPermitted, because `Files::map` takes NotPermitted to mean "no MAPs here" for a while.

**The starters.** `taaj::images::image_with` asks a file past one MAP for a paged image first (`paged_image`: MAP_PROGRAM | MAP_PAGED, the file and one byte more), composes it into an alias, and falls back as before on any refusal. The shell, `taaj::start` and `posix_spawn` all come through here.

**mmap (J79).** `__taaj_file_map` asks with MAP_PAGED for a mapping past one MAP. Read-only and private mappings of the object work as for any paged object. mmap.c is unchanged.

**A file written while a program runs from it.** The write succeeds; there is never an ETXTBSY. The running program keeps reading the old bytes from the held blocks. The map cache forgets the object at the change, so the next start's MAP makes a new object of the new file.

## Merging with k161-pagesize-2

MaK's k161-pagesize-2 (TheKernel 90b7a7c, TheTaaJ cb0d8fdd0) does not change process.rs. It links AArch64 programs so that address and file offset agree within 64 KiB, so more pages are `elf::Page::File` at 16 and 64 KiB pages, and it batches reclaim in bytes. This branch uses the same `elf::Page::File` classification and touches neither reclaim.rs nor shell.rs. After the merge, more of an AArch64 program's pages are lazy file pages. Nothing conflicts by hand. The two meet in the abi crate's `pager` module (CLEAN) and in Makefile test lists, which are textual neighbours only.

## Bugs

1. **A program started paged died at its first instruction.**
   - *Evidence:* the first paged64-test boot logged `user instruction fetch at 0x9bcd32b91f: page not present`, then `"pagedrun" killed: page fault`.
   - *Cause:* each CPU's fault entry sent only reads and writes to `fault_in`; an instruction fetch at a missing page was always a fault. The code pages are now file pages, so they are not there yet.
   - *Fix:* `process::fetch_in`: only file pages are filled for a fetch. It is wired into x86_64, AArch64, RISC-V and LoongArch.
   - *Proof:* paged64-test and aarch64-paged-test pass. A fetch elsewhere still ends the program (boot64-test's and aarch64-test's self-tests kill peek, cli, port, memro and gs as before).
2. **A paged object would have outlived its program.**
   - *Evidence:* found by reading. `FilePages` held the object in an immutable field, freed only when the `Process` itself was dropped (its handle closed, its parent's wait done), not when the program ended. The fs's "let go" line, and the hold's release, would wait on the parent.
   - *Fix:* the object is behind an `IrqLock`, taken in `last_thread_gone` with the mappings and images.
   - *Proof:* paged64-test's two "let go" lines for /pagedrun come at each program's end (first after the overwrite, second after its removal).
3. **TaajFS: a mutant of `release_hold` survived the first tests.**
   - *Evidence:* mutant 5 (free a retained block even if another hold reaches it) passed the hold tests.
   - *Cause:* no test had two holds sharing blocks.
   - *Fix:* `two_holds_of_one_version_keep_it_until_both_go`.
   - *Proof:* the mutant now fails. A first mutant run had also filtered the tests by "held", which missed `blocks_kept_for_a_hold_are_free_on_the_disk`. Rerun with "hold", mutant 3 is killed by it.
4. **The paged64-test's first boots refused the program, for want of names and for its arguments.**
   - *Evidence:* "not given init and the files", then pagedprog exited 2.
   - *Cause:* `with files` grants no `init` (`with programs` does), and `taaj::arguments()` has no program name at index 0.
   - *Fix:* both, in the test and in pagedprog.
   - *Proof:* the passing boots.

## Tests, mutants

**Host:**
- kernel64 `cargo test --lib` (x86_64 Linux): 772 passed, 4 of them memory::filepages's new tests.
- taajfs: 419 passed, the five new hold tests among them. They check that a held file reads as it was through writes, cuts, removal, a rename over it and churn that writes every free block; holds made in a group; retained blocks free on the disk and the volume clean after a "crash"; two holds sharing blocks; and shrinking refused.
- fileserver: 248 passed, with new tests for the paged map cache, MAP_PAGED in `mapped`, and DiskStore's holds.
- servicefile's user_files test passes (no manifest changed).

**Hand mutants, each applied alone and restored:**
- 14 in taajfs and fileserver: keep_held's insert or its condition, update_free_map's keep, the disk map's freeing of retained blocks, the commit's re-keep, release_hold's sharing check, shrink, hold_file's data blocks, rebuild's keep, the paged cache's count, `remove`'s count, MAP_PAGED's length limit, clones refused, read_held's length.
- All 14 are killed, two of them after bug 3's fixes.

## Measured

(see the testing note)

## Not done

- **An fs restart.** A program touching a page not read yet, after the file service restarted, is ended: the pager is gone and the page lost. The same holds for any pager. K146's hold keeps no pager channels, and the holds live in the old service's memory.
- **A crash while files are held.** It leaks nothing on the disk, because the map on the disk has held blocks free.
- **Shrinking a volume** waits until no program runs from a file held on it.
- **imaged** (linked programs, K216) maps the program file it is given. For a paged one, its reads fill pages. It still makes its own composed image, so linked programs are not paged.
- **MaK's J79 parts** (mappings over 4 MiB that are shared and writable) come next, on these objects.

## Testing note

(boots below)
