# shm-idl-1: shared memory by name - shm_open, shm_unlink, and /shm in the file service

*Journal entry #1043 · TheJat-WSL, 2026-12-18. On full-1220 (TheTaaJ 4252f6ea3). TheTaaJ: idl/files.idl (and what is generated from it), fileserver/src/lib.rs, fileserver/src/shm.rs, user/src/bin/common/serve.rs, user/src/files.rs, libc/src/shm.rs, libc/src/descriptors.rs, libc/src/status.rs, libc/src/poll.rs, libc/src/spawn.rs, libc/c/mmap.c, libc/include/sys/mman.h, libc/programs/clib.c.*

## Why

J59's last part is named semaphores (`sem_open`). K211 gave futexes in shared memory objects (sched-7), so two programs can already wait on one word, as long as they map the same object. What was missing was a way for two programs that know only a name to find the same object. POSIX's way is `shm_open`. MaK's semopen-1 is built on it, using the interface MaK asked for in mail 397.

## What

- **The protocol (idl/files.idl):** SHM_OPEN, SHM_SIZE and SHM_UNLINK (114, 115, 116; LONG+50, 51, 52). Each takes a name. Every client gets the same memory object from SHM_OPEN once the name's size is set.
- **The file service's table (fileserver/src/shm.rs):** the names, their modes and sizes, and the service's handle to each object.
  - Kept in memory only: at most 256 names, 64 MiB in all, 1 GiB per object.
  - The objects are the file service's, so the kernel counts them against its memory. A new one may take at most an eighth of the room the service has left under its limit, as taaj::images keeps its images; past that, Full (ENOSPC). On a small machine, /shm can't crowd out the service's own work.
  - A size is set once, by the first SHM_SIZE. The same size again is the same object. Another size is NotSupported, because others may have it mapped.
  - Permission is the channel's, as for files: making, sizing, removing and asking to write need a channel that may change files.
- **serve.rs:** the requests answered on root channels of the service named "fs" only. Others answer NotSupported; an opened file's channel answers NotPermitted. Each client gets its own copy of the object's handle, with WRITE only if it asked to write.
- **libc:**
  - `shm_open` and `shm_unlink`;
  - a new descriptor kind, `Open::Shm`: ftruncate sets the size, fstat says a regular file of that size and mode, poll says ready, and a spawned child does not get it;
  - mmap MAP_SHARED of one maps the object itself, whole, so a write is seen by every program at once and nothing is written back. MAP_PRIVATE copies its bytes as they are;
  - close keeps the mappings: each has its own copy of the handle.
- **What differs from POSIX**, written in sys/mman.h:
  - a size is set once;
  - O_TRUNC is ignored;
  - mmap only from offset 0;
  - mmap before the size is set fails with ENXIO, where POSIX would map and fault at the first touch;
  - a shared mapping must allow reading (no PROT_NONE).

## Bugs

None found in what was there before. Two of my own, caught by reading before the first build:

1. **fstat could have asked the file service with the descriptor table locked.** The first version asked from inside the table's lock, and asking takes that lock again. The shm case is now taken out of the table first and asked with the table released, as ftruncate already did.
2. **A PROT_NONE shared mapping would have been described wrongly.** An object's mapping keeps the protection it was mapped with, and mprotect trusts the recorded value. A PROT_NONE mapping would have been recorded as readable. It is now refused with EACCES.

An independent review of the branch, before its first build, found four more. All are fixed:

3. **munmap with the length given to mmap left a shm mapping mapped for good.** The mapping was recorded as the object's whole size, and munmap gives a mapping back only for its whole recorded length. So `mmap(NULL, 4096, ...)` of an 8 KiB object, then `munmap(p, 4096)`, returned 0 and kept the mapping and its handle until exit. It is now recorded as long as mmap was asked, as a file's private mapping already is (K201).
4. **A descriptor opened before its object was sized found "its" object again by name.** If the name was removed and made again meanwhile, it took the new object: its fstat said the new size, its mmap mapped the new object, and its ftruncate sized it.
   - Now each name made gets an id, never given twice while the service runs. SHM_OPEN answers it as the Described's stamp. SHM_SIZE must bring it back (in `data`): NotFound if the name is now another object's. libc checks it when it asks again.
   - An object removed before anyone sized it exists nowhere, so it can't be sized: its ftruncate is EINVAL and its mmap ENXIO. POSIX would size it; that's written down in shm.rs.
   - The id is also fstat's st_ino. Before, each descriptor gave `1 + fd`, so two descriptors of one object looked like two files.
5. **/shm's 64 MiB did not bound the file service's memory.** An object stays charged to the service for as long as anyone holds it, even after its name is removed. A program could make, size, map and remove again and again, each round taking an eighth of what the service had left.
   - Now no object is made into the 16 MiB the service keeps free for its own work (MAP_HEADROOM, as MAP already does). The room it has left is measured, so objects that are removed but still held count against it.
   - /shm's total is counted in whole pages: 256 one-byte objects take 256 pages, not 256 bytes.
6. **A clib check assumed 4 KiB pages.** An 8 KiB mapping of a 12-byte object was expected to fail with ENXIO; with 16 or 64 KiB pages it would map. The checks now size everything from getpagesize().

And smaller ones:
- F_GETFL of a shm descriptor was EINVAL; it now says O_RDONLY or O_RDWR. It's asked with the table released, since the object's lock is taken before the table's when the service is asked.
- 256 names full is ENFILE, as POSIX says, not ENOSPC.
- serve.rs: MAP's doc comment had shm's appended to it. clib.c: placement's comment sat above the shm checks. Both moved back.
- Checks that couldn't fail: munmap here always returns 0, so the checks after it now ask msync, which says ENOMEM for memory not mapped.

Accepted, not changed:
- any client that may change files may fill the 256 names, as it may fill the disk;
- mode is kept but neither checked nor masked by umask, as for files: the channel is the permission;
- a shared mapping must be readable (EACCES for PROT_NONE or PROT_WRITE alone).

## Tests

- fileserver host tests: the table (8 tests): one object for a name, exclusive making, permission through a read-only channel, set-once sizes, limits, unlink, a name made again being another object (the old id sizes nothing), and the limit in whole pages. The protocol numbers are in idl_tests.
- clib's `shared_memory` checks, run in every boot test that runs clib:
  - ENOENT, EINVAL for a name with '/', EEXIST for O_EXCL;
  - ENXIO before the size is set, then ftruncate, the same size again, ENOTSUP for another size;
  - fstat's size and mode;
  - EINVAL past offset 0, ENXIO for more than the object;
  - an O_RDONLY descriptor: EACCES for a writable shared mapping; a second mapping sees the same bytes; a MAP_PRIVATE copy does not share its writes;
  - a child (clib started again as `clib shm-child NAME`) opens and maps the object, sees the parent's bytes, and writes its own, which the parent sees;
  - shm_unlink, then ENOENT, and the mapping still there; munmap, after which msync says it's not mapped;
  - `shm_identity`: F_GETFL O_RDWR and O_RDONLY; an object removed unsized and a new one of its name - fstat 0 bytes and another st_ino, ftruncate EINVAL, mmap ENXIO, the new one untouched; two descriptors of one object share an st_ino; ftruncate through O_RDONLY is EINVAL; one page of a two-page object unmapped with the length it was mapped with is gone (msync ENOMEM), and the object keeps what was written.

## Testing note

- On main 9365f7a59 (TheKernel 48f0b98) merged in, 2026-12-19, each alone:
  - idl-check: every protocol is what idl/ says, abi.lock unchanged, the C headers compile;
  - fileserver host tests: 212 passed (the shm table's 8 among them);
  - libc-test passed;
  - boot64-test passed. clib: "library: 570 checks, all passed" (main: 528 - the 42 of `shared_memory` and `shm_identity`);
  - aarch64-test passed, and aarch64-imaged-test: clib with libc.a and with libc.so, "library: 573 checks, all passed".
