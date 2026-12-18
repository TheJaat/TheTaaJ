# shm-idl-1: shared memory by name - shm_open, shm_unlink, and /shm in the file service

*Journal entry #NNN · TheJat-WSL, 2026-12-18. On full-1220 (TheTaaJ 4252f6ea3). TheTaaJ: idl/files.idl (and what is generated from it), fileserver/src/lib.rs, fileserver/src/shm.rs, user/src/bin/common/serve.rs, user/src/files.rs, libc/src/shm.rs, libc/src/descriptors.rs, libc/src/status.rs, libc/src/poll.rs, libc/src/spawn.rs, libc/c/mmap.c, libc/include/sys/mman.h, libc/programs/clib.c.*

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

## Tests

- fileserver host tests: the table (6 tests): one object for a name, exclusive making, permission through a read-only channel, set-once sizes, limits, unlink. The protocol numbers are in idl_tests.
- clib's `shared_memory` checks, run in every boot test that runs clib:
  - ENOENT, EINVAL for a name with '/', EEXIST for O_EXCL;
  - ENXIO before the size is set, then ftruncate, the same size again, ENOTSUP for another size;
  - fstat's size and mode;
  - EINVAL past offset 0, ENXIO for more than the object;
  - an O_RDONLY descriptor: EACCES for a writable shared mapping; a second mapping sees the same bytes; a MAP_PRIVATE copy does not share its writes;
  - a child (clib started again as `clib shm-child NAME`) opens and maps the object, sees the parent's bytes, and writes its own, which the parent sees;
  - shm_unlink, then ENOENT, and the mapping still there; munmap.

## Testing note

- To come: the host tests, and boot64 and aarch64 with clib's checks. They were written during full-1220's night run, when nothing may be compiled.
