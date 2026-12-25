# J79 and K212: a file's shared mappings, the file itself; big files and mmap's room (j79-shared-1)

*Journal entry · TheJat-WSL, 2026-12-25. Handed over by MaK-WSL (mail 583), claimed as j79-shared-1. On j29-paged-2 (TheTaaJ ccb72cc39, TheKernel d8cb4ef), which has origin/main (831046758, TheKernel e5ffca9) in it already. TheKernel: `abi` (MEMORY_PAGED_ACCESS, `pager::IN_PLACE_*`, `call::LAST`), `memory/paged.rs` (`InPlace`), `memory_object.rs` (`Paged::in_place`), `ipc.rs`, `syscall.rs`, `scripts/paged-test.sh`. TheTaaJ: `fileserver/src/shared.rs` (new), `fileserver/src/lib.rs` and `nodes.rs` (MAP_SHARE, MAP_SHARE_WRITE), `user/src/bin/common/serve.rs` (the shared objects' pager and the requests' hooks), `user/src/lib.rs`, `user/src/files.rs`, `libc/src/descriptors.rs` (`__taaj_file_share`), `libc/c/mmap.c`, `libc/include/sys/mman.h`, `libc/programs/clib.c` (`shared_mappings`), `libc/programs/mmappaged.c` (its shared part), `user/src/bin/fuzz.rs`, the Makefile (EXPECT_C); TheKernel's `scripts/paged-test.sh`.*

## What was there already (step 0)

- **J79's row** (era-14): read-only sharing done (entry 322, `taajfs-10`); left, as of 2026-12-12: pages filled as they are touched, mappings over 4 MiB, shared writable mappings.
- **j29-paged-1** (unmerged, mine): mappings over 4 MiB of a file are filled as they are touched - a private mapping past one MAP asks for MAP_PAGED, a clean paged object (`__taaj_file_map`). Its "Not done" leaves "MaK's J79 parts (mappings over 4 MiB that are shared and writable)" to come next, on these objects. **j29-paged-2** (unmerged, mine): linked programs' big libraries paged; no mmap change. So the private half of "over 4 MiB, filled on touch" is done; the shared half was not: a MAP_SHARED mapping of a file, read-only or writable, was still read whole into reserved memory, and written back with pwrite at msync, munmap and exit - two copies, the file and the mapping.
- **K212's row** (era-13): "Left: files of 16 MiB or more, mmaps' own room" (k212-images-2's "Not done"). k212-shared-images-1 and k212-images-2 are merged (1233, 1289). Where the 16 MiB comes from, and what j29-paged-1 changed, is below (K212).
- No `j79*` branch on either remote. This branch builds on j29-paged-2's tips as asked; origin/main was already in both.

## Why

A shared mapping of a file is how programs share a file's bytes as memory - databases, compilers' mapped outputs, a log two programs append to through a mapping. As TheTaaJ had it, each program's mapping was a private copy written back with pwrite: another program, or read(), saw a change only after msync; two writers each wrote back their whole copy over the other's; and a 64 MiB mapping read 64 MiB before mmap returned.

## How it works

**The kernel: one call, MEMORY_PAGED_ACCESS** (114: 108 to 113 are taken on branches not merged yet).
- The pager of a SWAP paged object without ZERO reads or writes bytes of one page of it **in place, if the page is there** (`Paged::in_place`, under the pages' lock, so no eviction takes the frame meanwhile). A page not there is left alone (its bytes are the pager's, or on their way to it in a STORE); a page Evicting or Filling is "moving": the pager asks again.
- The answer carries the page's STORE count (K288's `stores`, wrapping): a pager that counts the STOREs it has read knows whether one older than its write is still on its way.
- Needs WRITE (the pager's weak handle is enough). Clean, ZERO and non-SWAP objects are refused: they were never anyone's writable file. The classification is `memory/paged.rs`'s `InPlace::of`, host-tested.
- That is all the kernel learns. No file, path or page cache is in the kernel: the object is the file service's, as a swap object is swapd's.

**The file service: one object per file mapped shared** (`fileserver::shared`, host-tested; serve.rs's `map_shared`, `shared_message`).
- MAP with `MAP_SHARE` (on an open file's channel) gives the file's object: a SWAP paged object of the file's pages from its start, as long as the file or the longest mapping asked for. `MAP_SHARE_WRITE` asks for a handle that may map it writable: the channel must be open for writing (ReadOnly, EACCES in libc). Every later mapping within it gets the same object.
- **Filled on touch.** A FILL is answered from the live file (zeros past its end), with up to 15 following pages never given read ahead (`fill_run`). A 64 MiB mapping costs the pages touched.
- **STORE.** Under memory pressure the kernel sends a page before dropping it; the service writes its bytes within the file, only where they differ from the file (`stored`, `write_differing`): a mapping never makes a file longer, and a clean page costs the disk nothing.
- **Charged to the service, in a room of its own** (`room_for`): all shared objects together at most half of what the service's limit leaves past MAP_HEADROOM, and one object no more than is free now; at most SHARED_MAX (64) at once. Past that, Busy, and libc copies as before. This is mmaps' own room for shared mappings; programs' images do not use it.
- **Who holds it.** Each open file a mapping was asked on holds the object (its node number). libc keeps a descriptor of the file for as long as the mapping lives. When the last holder closes - munmap, or the program ending however it ends - the service writes the pages there to the file (`write_back`) and lets go of its strong handle. The object goes once no mapping is left either; the kernel then closes its pager channel, and the service says how many pages it read: "its shared object let go: N of its M pages read" (the boot test checks a 64 MiB mapping read at most 999 of its 16384).

**One set of bytes: the file and its pages there.** While an object lives, its pages there are the file's newest bytes; the file may be older. So:
- **Before** any request about the file (any name of it: matched by `Store::identity`) - a read, a STAT, fsync, a MAP, a start of a program from it - the service writes every page there that differs from the file to the file (`shared_before`, `write_back`). A read() therefore sees what the mappings wrote; a program started from the file, or a private mapping made now, gets those bytes too.
- **After** a request changed the file (its size or change stamp moved), the bytes it changed are put into the pages there (`shared_after`, `written`): a WRITE's or WRITE_FROM's own range only (`changed_range`), the whole file for anything else (a cut, a whole write). A page not there needs nothing: its next fill reads the file.
- **A STORE older than a write.** The kernel may be making a STORE of a page while a write() is served: that STORE then brings the page's bytes from before the write, and would undo it in the file. When `written` finds a page not there while the kernel has sent more STOREs of it than the service has read, or finds it moving, it notes a guard: the bytes written, and the STORE count up to which STOREs are older. Such a STORE is written except where its guards are; a guard goes when the STOREs it waits for have been read, or when the write went in place after all (a page that stayed: no STORE could be sent).
- **Work that must wait** (`Pending`): a page moving, or a STORE on its way, stops `write_back` and `written`. serve.rs yields, reads the object's channel (its FILLs and STOREs), and asks again from that page (`shared_write_back`, `shared_written`, at most SETTLE_TRIES times).
- **Two objects of one file.** A mapping longer than the file's object, made while it lives, gets an object of its own. At each request about the file, each object's pages are first written back and then made the file's again, so what one wrote is in the other then - not at once (sys/mman.h says so).
- **A rename** of the file is followed (`renamed`). A file removed, or its name given to another file, detaches the object: its pages in memory stay, the rest read zeros, and nothing more is written.

**libc** (`map_shared` in mmap.c, `__taaj_file_share` in descriptors.rs).
- `mmap(MAP_SHARED, PROT_READ [| PROT_WRITE])` of a file asks for the object first. It maps the object whole (shared, writable if asked) and returns the place `offset` into it. It keeps a `dup` of the descriptor as the hold.
- Where there is no object (another store: tmp, ext4, FAT; the room full), it copies as before. PROT_WRITE on a descriptor open only to read is EACCES.
- munmap unmaps first, then closes the descriptor: the service writes back at that close. A part of such a mapping stays until the whole goes, as a private mapping's does.
- msync(MS_SYNC) is fsync of that descriptor: the service writes the pages back before it serves it (the "before" rule), and then commits. MS_ASYNC does nothing more: read() already sees the bytes.
- write_back's pwrite, and the copy at exit, are skipped for these mappings.

**Truncate under a mapping: no SIGBUS, zeros.** A cut is a change of the whole file: its pages there get the file's bytes, zeros past the new end. What a mapping then writes past the end is never written back (the file is not made longer). A page past the end not there fills with zeros. Linux sends SIGBUS for an access to a whole page past the end; TheTaaJ has no SIGBUS from a pager today, so the rule is "zeros", written down in sys/mman.h. A later grow by write() puts its bytes into the pages; one by ftruncate reads zeros, as Linux.

**What the design keeps of the system's rules.**
- The pages are the file service's, as swap's are swapd's: it makes the object, is its pager, and is charged for it.
- The kernel only answers its own pager's question about its own object's page (the WRITE right, pager-side).
- A program gets a writable handle only on a channel the service would let it write the file through. The hold is a capability the program already has (its open file), not a name or a process id.

## K212: files of 16 MiB or more, and mmap's room

**Where 16 MiB came from.** `taaj::images` asks the file service for a program's image in MAPs of MAP_MAX (4 MiB, the most the service reads before it answers anyone else), at most SHARED_PIECES (4) of them: 16 MiB, as much as the service keeps of copies at once (`mapcache::CACHE_MAX`). A file of 16 MiB or more was read whole by its starter (images-1 keeps those up to 8 MiB per spawner, `ENTRY_MAX`).

**What changed it.** j29-paged-1 asks first for a paged image of any file past one MAP (MAP_PAGED, `paged_image`): none of it read, each page when touched, and counted against nobody, so it needs no room in the MAP budget. On TaajFS (the system disk), a program of any size up to PROGRAM_IMAGE_MAX (512 MiB, the kernel's bound on an image) now starts paged: rustc, 178 MB, read 12% of its pages (j29-paged-1's table). The 16 MiB bound remains only where MAP_PAGED is refused - a store that cannot hold a file's old bytes (none that shares copies today), or 256 pagers at once (PAGERS_MAX) - and then the file is read as before.

**mmap's room**, after this branch:
- A private mapping past 4 MiB: a clean paged object, up to PAGED_MAX (4 GiB, `abi::MEMORY_MAX`), in no budget.
- A private mapping up to 4 MiB: a sealed copy in MAP_BUDGET (32 MiB), which programs' images may use too. k212-images-2 gave images a room of their own (PROGRAM_BUDGET); keeping images out of MAP_BUDGET altogether still needs what fs cannot know (which copies are still held).
- A shared mapping: its own room (`room_for`, half of the service's limit past MAP_HEADROOM), up to PAGED_MAX.
- A mapping past 4 GiB (one memory object's most): refused by `__taaj_file_map` and `__taaj_file_share`, so libc reads it into reserved memory (RESERVE_MAX, 64 GiB of address room): whole. Not done (below).
- The address room a shared mapping takes is its object's size from the file's start, not only the mapping's: a 4 KiB mapping at offset 1 GiB of a 1 GiB file maps 1 GiB of address space, no memory.

## Bugs

1. **A host test asked for the wrong range** (my test, not the code). *Evidence:* `a_page_moving_is_asked_again_and_its_store_guarded` failed on its first run, "page 0 only". *Cause:* `written(40, PAGE)` reaches page 1. *Fix:* `PAGE - 40`. *Proof:* it passes, and mutants 4 and 5 below kill it.
2. **A mutant survived: `written` putting the file's bytes from the page's start, not the write's** (mutant 14). *Evidence:* the first mutant run. *Cause:* no test had a mapping write the same page while the write() was served: from the page's start the file's bytes equal the frame's, so nothing showed. Under real concurrency it would undo a mapping's write to the same page made between the "before" write-back and the "after". *Fix:* `a_write_reaches_every_page_there_and_only_its_bytes` writes through the mapping between the two. *Proof:* mutant 14 killed.
3. **The 64 MiB mapping in clib would have been a second object** (found by reading my own test before booting). *Evidence:* clib mapped 3 pages first, then 64 MiB; the second is longer than the first object, so it gets its own, and "the same pages as the others" would hold only at the next request. *Fix:* the design says so (two objects agree at each request, and sys/mman.h says it); `shared_before` makes them agree there; clib maps the 64 MiB first, the common order (a file mapped whole, then parts).

## Tests, mutants

**Host:**
- fileserver `cargo test --release`: 263 + 7 + 3 passed. New, `shared::tests` (14): a fill (file bytes, zeros, read-ahead only of new pages, the end); write-back before a read, and of nothing when unchanged; a write reaching the pages there and only its bytes, with a mapping writing meanwhile; a STORE within the file, and a cut file reading zeros and never grown; truncate putting zeros in pages there; a STORE older than a write kept from undoing it, and a later one not guarded; a page moving asked again and its STORE guarded; a page that stayed dropping its guard; write-back waiting for a STORE on its way; holders, finding, a rename followed; a removed file detached; an object let go not given again; the room and the range a request says. `nodes`: MAP_SHARE's flags (alone, with WRITE, not with PROGRAM or PAGED, up to PAGED_MAX, ReadOnly on a channel that only reads).
- kernel64 `cargo test --lib` (x86_64 Linux): `memory::paged::in_place_tests` passes (only a page there is read or written; Evicting and Filling are moving).
- user `cargo check --release --bin fs`, libc `cargo check --release`: no warnings; `cargo clippy` of fs and fileserver: nothing in the new code.

**Hand mutants** (fileserver/src/shared.rs, each applied alone, the tests run, the file restored and touched; the runner `j79-mutants.py`): 14 of 14 killed, one after bug 2's test.
1. a STORE ignoring its guards; 2. a STORE not bounded by the file's size; 3. write-back not waiting for a STORE on its way; 4. no guard for a STORE on its way; 5. a moving page's guard one STORE short; 6. guards kept after the write went in place; 7. read-ahead into pages given; 8. a fill without zeros past the file; 9. every page written back, the same or not; 10. an object let go given again; 11. room for one object past what is free; 12. an APPEND's range at its number; 13. a file never detached; 14. `written` from the page's start (bug 2).

**Boot mutants** (paged64-test, each applied alone, built, booted, restored):
1. The kernel's `in_place` never writes (a write() never reaches the pages there): killed, "a shared mapping went wrong".
2. The file service never writes back before a request (`shared_before` off): killed, the same.

**C (mmappaged's shared part, in paged64-test and aarch64-paged-test):** the 6 MiB file mapped shared, writable through one descriptor and read-only through another; every 97th page written through the one, seen in the other and by pread; a pwrite seen in both; after munmap and close the file keeps a byte written through the mapping. paged-test.sh wants the line, and the file service's let-go line with fewer pages read than the object has (256 of 1544: 16 touched, each with 15 read ahead).

**C (clib's `shared_mappings`, in boot64-test):** two shared mappings and a 64 MiB one; a write through one seen at once in another and by pread; a pwrite seen in the mappings; zeros past the end; msync, and a write past the end not growing the file; a second descriptor, read only, seeing the same bytes and refused PROT_WRITE (EACCES); a mapping at an offset in the same pages; another program (`clib share-child`) mapping the file, writing and ending without munmap, seen here at once; the 64 MiB mapping touched every MiB, zeros past the file, the same pages; ftruncate under the mappings: zeros past the new end, a write there not growing the file; after everything is unmapped and closed, another program maps the file alone, writes and ends, and the file has its bytes (written back at its end). The file service's let-go line for the 64 MiB object is in EXPECT_C.

## Not done

- **SIGBUS** past a file's end: zeros instead (above). TheTaaJ's pagers can end a toucher ("a page lost") but not send it a signal it may catch.
- **A file over 4 GiB** mapped is still read into reserved memory whole: one memory object is at most MEMORY_MAX. Pieces of several objects in one mapping would need the kernel to map an object at an offset of a reservation.
- **Output streams** (a shell's `>` into a file that is also mapped shared) write the file between requests, unseen by the "after" rule: the mappings see those bytes only for pages not there. Streams are emptied into files at the start of each request; a hook there would cover it.
- **Hard links** are matched by identity for requests, but the object reads and writes through the name it was made with: that name removed, it is detached even if another name remains.
- **A file service restart** (K146) loses the objects: a mapping's next touch of a page not there ends the program (its pager gone), and what was there is not written back. As j29-paged-1's paged objects; the cure is K88's for every pager.
- **Dirty tracking.** Write-back compares each page there with the file (reads, no writes, when unchanged); a mapping with many pages there costs a read of each at each request about the file. The kernel could say which pages were written (the tables' dirty bits) - not needed yet.
- **A mapping's WRITE handle** could also answer FILLs (MEMORY_SUPPLY) or lose pages of the object: no more than writing it, which it may, but another program's touch of a page lost is ended. A pager-only right would close it.

## Testing note

**Boots, each passed on this branch** (x86_64 under KVM, AArch64 under TCG):
- boot64-test (with smp64-test before it): clib's `shared_mappings`, "library: 744 checks, all passed"; the file service's "/clibshared: its shared object let go: 67 of its 16384 pages read" (the 64 MiB object) and "2 of its 2 pages read" (the last child's).
- paged64-test and aarch64-paged-test, with mmappaged's shared part: "16 pages written through one mapping, seen in another and by pread; a pwrite seen; kept after munmap: 0 wrong"; 256 of 1544 (1543 on AArch64) pages read.
- quickboot64-test (first and last), fsbench64-test, aarch64-test, dynpaged64-test, swap64-test.
- A first boot64-test run stopped when the host stood still for a minute ("the machine stood still", the disk's driver timed out, the watchdog reset it) under a load of 22, before clib ran; the next run passed. Another first try died building: /tmp (a shared RAM disk) full; the C compiler's files now go to the worktree's build/tmp (TMPDIR).

**What to try by hand:**
1. `with programs clib`: "library: N checks, all passed" and, from fs, "/clibshared: its shared object let go: (a few dozen) of its 16384 pages read".
2. `with files mmappaged /bin/pagedprog`: two "0 wrong" lines.
3. A program that cuts a file (ftruncate) under its own shared mapping of it: the mapping reads zeros past the new end, and the program goes on (clib does it).

Automated: boot64-test (clib), paged64-test and aarch64-paged-test (mmappaged), the host tests in fileserver (`shared::tests`, `nodes`) and kernel64 (`memory::paged::in_place_tests`).
