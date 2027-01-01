# J29, j29-seal-1: what J29 has left, read against the tree - the keyboard's shell seals already; first-touch paging needs the kernel's fault path

*Journal entry · TheJat-WSL, 2026-12-25. From origin/main (831046758). TheTaaJ only: docs/items/thejat-vm.md (J29's row) and this entry. No code: the half of J29 left that is not done needs the kernel's fault path, which this lane was told not to change, so what it needs is written here instead. Nothing to build or boot.*

## Step 0: what was there before

The user's rule for this lane: nothing built twice. So, before any code:

- **J29's row** (docs/items/thejat-vm.md) said, "checked 2026-12-12", that two things were left:
  1. the keyboard's shell sealing what it starts (`shell.rs` reads a program into an object and starts it unsealed);
  2. pages read from the file only when first touched (K88's pager, entry 307).
- **Branches.** `git branch -r` for j29, seal, sh-, pager; `git log --all -i --grep=J29`. Every branch of those names is merged (sh-1, sh-fixes-1, sh-fixes-2, sh-jobs-2, dot-sh-1). Of the 111 branches not merged into origin/main, the 23 that change user/src/bin/shell.rs change other things (j99-system's /system/bin lookup, K161's page size, term-taaj-1). None touches fileserver/src/mapcache.rs or user/src/images.rs with anything paged.
- **The first thing left is done, on main, since 2026-12-13.** `3a54459d0` (night-b19's batch, entry 770, its item 27): "shell: a program's file sealed once it is read, as the other starters do". It came the day after the row was checked, and the row was never brought up to date. Since images-1 (`26fb65a50`, 2026-12-18, entry 989) the shell's `program_image` goes through `taaj::images::image`, which seals every image it hands out: the file service's composed MAP copy (images.rs, `shared_image`) and the file read here (`read_image`, its `memory_seal`).
- **The second is done nowhere.** `memory_paged` (K88) has three users on main: swap (user/src/swap.rs), the heap's swap (allocator.rs, heapswap) and pagecheck. Nothing pages a file. J79's row says the same of its own leftover ("pages filled as they are touched (K88's pager, entry 307)"): it is one piece of work for both items.

So this branch builds nothing: it puts the row right, and writes down what the second half needs.

## Why first-touch paging is not built here

A program today is loaded whole at its start (kernel64/src/process.rs, `load_from`). Each page that is all the file's is the sealed object's own frame, mapped then (`whole_page_of`: `object.frames()[page]`). The rest are copied, and .bss is filled on first touch (spawn-4). For a 182 MB rustc the whole file must be in memory before its first instruction, read by the file service or by the starter.

To read a page only when the program first touches it, the image must be a paged object (K88) that the file service fills, and the kernel must leave its pages unmapped at the start. Four things stand in the way. The first two are the kernel's fault path, which this lane must not change (process.rs's `fault_in*`, `fill*`, `copy_on_write`, `paged_fault`):

1. **A program's pages are never a paged object's.** `paged_fault` (process.rs:1450) answers only faults in `process.mappings`: MEMORY_MAP's regions, in MAPPING_AREA. A program's segments lie below MAPPING_AREA, in the page tables `load_from` filled. A first touch there is `fill`'s (zeros, .bss) or `copy_on_write`'s (K87), never the pager's.
2. **A paged page is never executable.** `paged_fault` maps every page with `mm::no_execute()`. Code pages filled on first touch would also need `mmu::code_written` (the instruction cache, on AArch64) when they arrive, as `map_page` does for a shared frame at load.
3. **A paged object cannot be sealed.** `MemoryObject::paged` sets `sealable: false`, so `memory_seal` refuses it (InvalidArgument). The loader shares an object's frames only if it is sealed (J58: nobody can write them). A paged object of a file would need a seal of its own kind: no writable mapping, ever, and a pager trusted to fill each page with the file's bytes.
4. **The file must not change under a running program.** Today the image is a copy: the program keeps its bytes whatever happens to the file. Filled later, page by page, a page would come from whatever the file holds then. Either the file service keeps the blocks of a file that is being run (a snapshot, or copy-on-write of its blocks), or it refuses to write such a file (Unix's ETXTBSY). That is a decision for the user and the file service's owner.

## What it would need

In the order it could be built, each step on its own branch:

1. **Kernel (needs the fault path):**
   - a program's read-only file segments as a region of a sealed paged object (the object, its offset, the protection, executable or not), in place of mapped frames;
   - a first touch there handled as `paged_fault` handles a mapping's, mapped executable where the segment is, with `code_written` on the frame;
   - `memory_seal` for a paged object: no writable mapping from then on, as for plain memory.
   
   This is `paged_fault`'s and `fill`'s code, and `load_from`'s. Pages written by relocations (K25, RELRO) stay copies made at load, as now.
2. **File service:** MAP answered with a paged object for a file past some size, filled from the file at each FILL (its key is the cached image's, the offset the page's), kept in fileserver's mapcache as the composed copies are now, and given back under K89's reclaim (its pages are clean: they can be filled again). Plus point 4's decision.
3. **Starters:** `taaj::images` (shell, `taaj::start`, posix_spawn) take the paged object as they take the composed copy now; nothing else changes for them.
4. **Tests:** a boot that starts a big program and counts the FILLs, fewer than its pages (pagecheck's way); and J79's mmap of a file through the same objects.

Steps 1 and 2 are each an L. They wait for the user to say whether the kernel's fault path may be opened for this, and for the decision in point 4.

## What was done

- J29's row: the shell's sealing marked done (3a54459d0, entry 770; images-1, entry 989). The second half left, with a pointer to this entry for what it needs.

## How I checked it

- `git merge-base --is-ancestor origin/<branch> origin/main` for each branch named above.
- `git log -S memory_seal -- user/src/bin/shell.rs`: 3a54459d0 (2026-12-13), then images-1.
- Read user/src/images.rs (`image_with`, `shared_image`, `read_image`), kernel64/src/process.rs (`load_from`, `whole_page_of`, `paged_fault`) and memory_object.rs (`MemoryObject::paged`, `seal`).
- `git grep memory_paged -- '*.rs'`: no user that pages a file.

## Bugs

None found. The row was out of date: it said the keyboard's shell started programs unsealed eleven days after it stopped doing so.

## Not done

- Pages read from the file only when first touched: everything under "What it would need".

## Testing note

Nothing to test by hand: no code changed. The shell's sealing is what imaged64-test and aarch64-imaged-test check (maplate needs its own image: entry 770).

| Type | You should see |
|---|---|
| `ps` after starting any program from the shell | nothing new: the seal is invisible; `maplate` (imaged64-test) finds its own image |
