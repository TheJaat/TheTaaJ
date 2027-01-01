/* sys/mman.h - memory mappings.
 *
 * On Unix, mmap puts a file's pages straight into a program's memory,
 * or gives it fresh zeroed pages. TheTaaJ's kernel reserves address
 * space whose pages get zeroed memory when first touched (MEMORY_
 * RESERVE), and maps memory objects, copy-on-write if asked; the file
 * service is a separate program, so files are read, not mapped. So
 * here:
 *
 *   MAP_ANONYMOUS      fresh zeroed memory, page-aligned, reserved: a
 *                      page takes memory only once touched, so mapping
 *                      1 GiB and using 1 MiB costs 1 MiB
 *   a file, MAP_PRIVATE, PROT_READ or PROT_READ|PROT_WRITE
 *                      the file's bytes from `offset`, read once into a
 *                      sealed memory object, mapped copy-on-write
 *                      (K201): a page the program writes becomes a copy
 *                      of its own, and the file never changes - what
 *                      MAP_PRIVATE means. Another private mapping of the
 *                      same file and place, unchanged since, in the same
 *                      program shares the pages it has not written. A
 *                      change to the file afterwards is not seen. Such a
 *                      mapping goes whole: munmap of a part leaves it as
 *                      it was until the rest goes, mprotect to other
 *                      than it was mapped with fails (EACCES), and
 *                      madvise(MADV_DONTNEED) keeps what was written
 *   a file, MAP_PRIVATE, any other protection (a pipe too)
 *                      read into reserved memory: a copy
 *   a file on the system disk, MAP_SHARED, PROT_READ with or without
 *   PROT_WRITE (j79-shared-1)
 *                      the file itself: the file service's one memory
 *                      object of the file, the same for every program
 *                      mapping it shared, its pages read in only as
 *                      they are first touched (a 1 GiB mapping costs the
 *                      pages used). A write through one mapping is seen
 *                      at once by every other, and by read() and by
 *                      anything else asked of the file service after
 *                      it; a write() to the file is seen by every
 *                      mapping. The pages a mapping wrote (the kernel
 *                      marks them) go to the file when the service is
 *                      asked anything about the file, when memory runs
 *                      low, and at the last munmap; msync(MS_SYNC) and
 *                      fsync put them on the disk, and fail with EIO if
 *                      some could not be written since the last asked.
 *                      The mapping holds the file open without a
 *                      descriptor: the descriptor may be closed, a
 *                      child is given none for it. PROT_WRITE needs a descriptor
 *                      open for writing (EACCES). Past the file's end a
 *                      mapping reads zeros, and what is written there is
 *                      never written: a mapping never makes a file
 *                      longer, and a file cut under a mapping reads
 *                      zeros past its new end - no SIGBUS. Goes whole,
 *                      as a private mapping does. Every mapping of a
 *                      file is one object, grown to the longest
 *                      mapping: each page of the file is one page of
 *                      memory, whoever maps it. A file renamed while
 *                      mapped, or its directory, is followed; one
 *                      removed or renamed over stays the mapping's file
 *                      (set aside) while the mapping lives
 *   any other file, MAP_SHARED and PROT_WRITE
 *                      read into reserved memory, and written back to the
 *                      file on msync, on munmap and when the program
 *                      exits: as far as the file went when it was
 *                      mapped (a mapping never makes a file longer). In
 *                      between, the file and the mapping are two copies:
 *                      a read() of the file, or another program's
 *                      mapping of it, sees the change only once it is
 *                      written back
 *   PROT_EXEC          code made at run time (jit-1), for a JIT - only
 *                      in a program whose manifest says `uses jit`
 *                      (libc asks the registry for "jit" at the first
 *                      PROT_EXEC); in any other, EACCES. Then only
 *                      PROT_READ|PROT_EXEC (or PROT_EXEC alone), on
 *                      anonymous private memory - mmap(MAP_PRIVATE |
 *                      MAP_ANONYMOUS), malloc's, a thread's stack - never
 *                      a file's mapping or a shared object (EACCES).
 *                      mprotect from PROT_READ|PROT_WRITE straight to
 *                      PROT_READ|PROT_EXEC is fine (LLVM's way): the
 *                      kernel makes the pages read-only on every CPU
 *                      first, then makes the instruction cache right,
 *                      then lets them run. One way: a page made code is
 *                      never writable again, nor read-only or PROT_NONE
 *                      (mprotect to anything else: EACCES) - only
 *                      munmap ends it. PROT_WRITE|PROT_EXEC is always
 *                      EACCES: no page is ever writable and executable
 *                      at once. A page never touched before it was made
 *                      code is zeros, and a jump there faults: write the
 *                      code first. __clear_cache is empty: the kernel
 *                      keeps the caches right at mprotect.
 *   MAP_FIXED          fails (EINVAL): the place cannot be chosen
 *   a shm_open descriptor, MAP_SHARED
 *                      the shared memory object itself, whole: every
 *                      program's mapping of it is the same memory, a
 *                      write seen by all at once (J59). From offset 0
 *                      only (EINVAL), no longer than its size rounded up
 *                      to a page (ENXIO), and not before its size is
 *                      set with ftruncate (ENXIO). The length asked
 *                      for is the mapping's: munmap of it gives the
 *                      whole object's mapping back. Shared, it is read,
 *                      or read and written: PROT_NONE, or PROT_WRITE
 *                      alone, fails (EACCES). MAP_PRIVATE copies its
 *                      bytes as they are
 *
 * shm_open(name, O_RDONLY or O_RDWR [| O_CREAT [| O_EXCL]], mode) and
 * shm_unlink(name): shared memory objects by name, kept by the file
 * service in memory (/shm) until removed and no longer mapped or open.
 * An object's size is set once, by its first ftruncate; another size
 * after that fails (ENOTSUP). close keeps its mappings.
 *
 * shm_open(SHM_ANON, O_RDWR, mode) (FreeBSD's, close-on-exec) and
 * memfd_create(name, flags) (Linux's; MFD_CLOEXEC the only flag - no
 * sealing): an object with no name, the program's own, made when
 * ftruncate sizes it (once, as above, up to 4 GiB) - no file service is
 * asked. It lives while a descriptor or a mapping of it does. As for a
 * named object, read and write are EBADF and lseek ESPIPE: it is mapped.
 *
 * taaj_shm_readonly(fd) (TheTaaJ's own, webkit-1): a new descriptor of
 * the same object that can only read - O_RDONLY, refused a writable
 * MAP_SHARED mapping (EACCES) and ftruncate (EINVAL), and so in every
 * program it is handed to (posix_spawn, sendmsg's SCM_RIGHTS), since
 * rights only shrink. Close-on-exec, the lowest free number. EBADF if
 * fd is not open, EINVAL if it is no shared memory object or not yet
 * sized, EMFILE with the table full. WebKit's read-only shared memory
 * handles are made with it.
 *
 * munmap with a mapping's start and its whole length gives it back,
 * address space and every page. Asked for part of one, it gives that
 * part's memory back and puts it out of reach (a touch faults, as on
 * Unix), but the address space stays reserved until the whole mapping
 * is unmapped. mprotect really changes what pages allow (TheTaaJ's
 * MEMORY_PROTECT): PROT_NONE, PROT_READ, or PROT_READ|PROT_WRITE - a
 * page that is written can also be read - on any page-aligned range of
 * one mapping (or of malloc's memory, or a thread's stack: all are the
 * kernel's reserved memory, but not the main thread's stack);
 * PROT_EXEC only as above (jit-1). A page out
 * of reach keeps its bytes. madvise(MADV_DONTNEED) gives a range's
 * memory back, and each page reads as zeros when next touched (for a
 * mapped file too: its bytes are not read in again); the other advice
 * changes nothing - MADV_FREE, MADV_DONTDUMP and MADV_DODUMP included
 * (Linux's numbers; libpas gives them). Memory
 * touched past the program's limit (setrlimit's RLIMIT_AS) ends the
 * program, "out of memory". The numbers are Linux's.
 *
 * TheTaaJ's own, for JavaScriptCore (webkit-1):
 *
 * taaj_mmap_aligned(length, alignment)
 *                      anonymous private read-write memory, as
 *                      mmap(MAP_PRIVATE | MAP_ANONYMOUS) gives, whose
 *                      start is a multiple of `alignment`: a power of
 *                      two from the page size to TAAJ_MMAP_ALIGN_MAX (64
 *                      GiB), else EINVAL. One reservation of the kernel
 *                      (MEMORY_RESERVE's alignment), nothing trimmed: a
 *                      64 GiB Gigacage on a 64 GiB boundary takes 64 GiB
 *                      of address space and no memory. MAP_FAILED with
 *                      errno: ENOMEM if the kernel refuses (no room, a
 *                      machine whose address space cannot hold it, or a
 *                      kernel too old for the alignment). munmap,
 *                      mprotect and madvise take it as any mapping
 * taaj_freeze(address, length, protection)
 *                      the pages read-only (PROT_READ) or out of reach
 *                      (PROT_NONE) for good - WTF's permanentlyFreezePages:
 *                      MEMORY_PROTECT's FROZEN. Whole pages of anonymous
 *                      memory (mmap's, taaj_mmap_aligned's - not malloc's,
 *                      whose pieces may be swap), or of the program's own
 *                      initialised and zeroed data (.data, .bss - not its
 *                      code, constants or RELRO). 0, or -1 with EINVAL:
 *                      another protection, not whole pages, not such
 *                      memory, a freeze to more than a page already has,
 *                      one that would leave more than 16 separate
 *                      frozen ranges of the program's data (the kernel
 *                      keeps at most 16), or a kernel too old for it. Afterwards only
 *                      taaj_freeze again, with the same protection or
 *                      less (PROT_READ to PROT_NONE), is taken: mprotect
 *                      of a frozen page - to anything, PROT_EXEC too -
 *                      madvise(MADV_DONTNEED) of it, and munmap of its
 *                      mapping, whole or in part, fail with EACCES, and
 *                      the mapping stays as it was. A system call is
 *                      refused a frozen page to write (EFAULT), as any
 *                      read-only page */

#ifndef _SYS_MMAN_H
#define _SYS_MMAN_H

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

#define PROT_NONE 0
#define PROT_READ 1
#define PROT_WRITE 2
#define PROT_EXEC 4

#define MAP_SHARED 0x01
#define MAP_PRIVATE 0x02
#define MAP_FIXED 0x10
#define MAP_ANONYMOUS 0x20
#define MAP_ANON MAP_ANONYMOUS
/* A file mapping, as opposed to MAP_ANONYMOUS: 0, as on Linux (the
 * historical BSD name; WebKit passes it). */
#define MAP_FILE 0
#define MAP_NORESERVE 0x4000

#define MAP_FAILED ((void *)-1)

#define MS_ASYNC 1
#define MS_INVALIDATE 2
#define MS_SYNC 4

#define MADV_NORMAL 0
#define MADV_RANDOM 1
#define MADV_SEQUENTIAL 2
#define MADV_WILLNEED 3
#define MADV_DONTNEED 4
#define MADV_FREE 8
#define MADV_DONTDUMP 16
#define MADV_DODUMP 17
#define POSIX_MADV_NORMAL MADV_NORMAL
#define POSIX_MADV_RANDOM MADV_RANDOM
#define POSIX_MADV_SEQUENTIAL MADV_SEQUENTIAL
#define POSIX_MADV_WILLNEED MADV_WILLNEED
#define POSIX_MADV_DONTNEED MADV_DONTNEED

void *mmap(void *address, size_t length, int protection, int flags, int fd, off_t offset);
int munmap(void *address, size_t length);
int mprotect(void *address, size_t length, int protection);
int msync(void *address, size_t length, int flags);
/* Advice: taken, and not acted on. */
int madvise(void *address, size_t length, int advice);

/* Memory locking (threads-sched-1): nothing of a program's memory is
 * ever written out to make room, so every page already stays; these
 * check their arguments (EINVAL for a range that wraps, mlockall's flags
 * as Linux's) and succeed. */
#define MCL_CURRENT 1
#define MCL_FUTURE 2
#define MCL_ONFAULT 4
int mlock(const void *address, size_t length);
int munlock(const void *address, size_t length);
int mlockall(int flags);
int munlockall(void);
int posix_madvise(void *address, size_t length, int advice);
int shm_open(const char *name, int oflag, mode_t mode);
int shm_unlink(const char *name);
#define SHM_ANON ((char *)1)
#define MFD_CLOEXEC 0x0001U
int memfd_create(const char *name, unsigned int flags);
int taaj_shm_readonly(int fd);
/* TheTaaJ's own (webkit-1): above. */
#define TAAJ_MMAP_ALIGN_MAX (1ULL << 36)
void *taaj_mmap_aligned(size_t length, size_t alignment);
int taaj_freeze(void *address, size_t length, int protection);

#ifdef __cplusplus
}
#endif

#endif
