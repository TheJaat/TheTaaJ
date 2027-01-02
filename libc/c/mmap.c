/* mmap.c - memory mappings (sys/mman.h says what they are here and
 * what they cannot do).
 *
 * Every mapping is reserved memory from the kernel (MEMORY_RESERVE,
 * through __taaj_reserve in memory.rs): address space whose pages get
 * zeroed memory only when first touched. So a program may map 1 GiB
 * and pay for the pages it uses - what allocators and compilers that
 * mmap big arenas count on - and munmap gives every page back. A file
 * is read into such memory: a copy - for MAP_SHARED with PROT_WRITE,
 * one written back to the file on msync, munmap and exit. mprotect, madvise's
 * MADV_DONTNEED and munmap of part of a mapping are the kernel's
 * MEMORY_PROTECT and MEMORY_DISCARD on that memory. A private mapping
 * of a file one may read is instead a sealed memory object mapped
 * copy-on-write (K201, map_private below), and a shared mapping of a file
 * on the system disk the file service's one object of the file, mapped
 * by every program that maps it so (j79-shared-1, map_shared below).
 * taaj_mmap_aligned is anonymous memory on a boundary the caller
 * chooses, and taaj_freeze pages made read-only or out of reach for
 * good (webkit-1): MEMORY_RESERVE's alignment and MEMORY_PROTECT's
 * FROZEN. A mapping with a frozen page is never unmapped, nor is a
 * frozen page given back or given more access: munmap, madvise's
 * MADV_DONTNEED and mprotect fail there (EACCES), and the mapping stays
 * in the list below, as the kernel keeps it. */

#include <errno.h>
#include <pthread.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

/* The page size, the kernel's (K161). */
#define PAGE ((size_t)getpagesize())

void *__taaj_reserve(size_t size);
void *__taaj_reserve_aligned(size_t size, size_t align);
int __taaj_freeze(void *start, size_t length, int readable);
int __taaj_unmap(void *start);
int __taaj_protect(void *start, size_t length, int access);
int __taaj_protect_code(void *start, size_t length);
int __taaj_has_jit(void);
int __taaj_discard(void *start, size_t length);
void *__taaj_object_begin(size_t size, unsigned long long *handle);
void *__taaj_object_private(unsigned long long handle, void *filled, int writable);
void *__taaj_object_map(unsigned long long handle, int writable);
void __taaj_object_close(unsigned long long handle);
int __taaj_file_map(int fd, long long offset, unsigned long long length, unsigned long long *handle,
                    unsigned long long *file_bytes);
int __taaj_file_read_into(int fd, unsigned long long handle, unsigned long long *got);
int __taaj_file_share(int fd, long long offset, unsigned long long length, int writable, unsigned long long *handle,
                      unsigned long long *file_bytes, unsigned long long *hold);
int __taaj_hold_sync(unsigned long long hold);
int __taaj_shm_object(int fd, unsigned long long *handle, unsigned long long *size, int *writable);
void *__taaj_shm_map(unsigned long long handle, int writable);

/* No memory object behind a mapping. */
#define NO_OBJECT (~0ULL)

/* MEMORY_PROTECT's access for a protection: PROT_WRITE means reading
 * too, as on every CPU TheTaaJ runs on. */
static int access_for(int protection)
{
    if (protection & PROT_WRITE)
        return 2;
    return (protection & PROT_READ) ? 1 : 0;
}

/* The mappings made, so that munmap knows a start from any other
 * pointer and how long each is. Threads may map and unmap at once:
 * the list is theirs one at a time. */
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static struct mapping {
    void *start;
    size_t length;
    /* A shared, writable mapping of a file: a descriptor of its own for
     * it (dup), where in the file it starts, and how many of its bytes
     * came from the file - what is written back. -1 for any other. */
    int fd;
    off_t offset;
    size_t file_bytes;
    /* A private mapping of a file (K201): the sealed memory object its
     * pages are until written, and which file and version it was read
     * from - another private mapping of the same, unchanged, shares it.
     * NO_OBJECT for any other. */
    unsigned long long object;
    dev_t dev;
    ino_t ino;
    struct timespec changed;
    off_t size;
    int writable;
    /* Anonymous private memory, the only kind that may become code
     * (jit-1): mmap(MAP_PRIVATE | MAP_ANONYMOUS). Not a file's copy, nor
     * a shared object's. */
    int anonymous;
    /* A shared mapping of a file that is the file service's object of it
     * (j79-shared-1): mapped whole from `base`, the mapping `offset` into
     * it; `hold` keeps the file open - what holds the object in the
     * service. A handle of the file's channel, no descriptor: never given
     * to a child, and no close, dup2 or closefrom of the program's can
     * close it. Nothing is written back here. */
    int shared;
    char *base;
    unsigned long long hold;
} *mappings;
static size_t mapping_count, mapping_room;

/* Where each mapping is in `mappings`, by its start (mem-fast-2): munmap
 * and mprotect of a whole mapping - nearly every call - find it at once,
 * not by a walk of the list, which among a program's few thousand
 * mappings took microseconds. Open addressing, probed one slot on,
 * never more than half full; NO_SLOT is an empty slot. Starts are
 * apart: mappings never overlap. The caller holds the lock. */
#define NO_SLOT ((size_t)-1)
static size_t *slots;
static size_t slot_count; /* a power of two, or 0 */

static size_t slot_of(const void *start)
{
    /* Fibonacci hashing of the page number: the product's bits from
     * 32 up, which every bit of the page number reaches. */
    unsigned long long page = (unsigned long long)(size_t)start >> 12;
    return (size_t)((page * 0x9E3779B97F4A7C15ull) >> 32) & (slot_count - 1);
}

/* The mapping starting at `start`'s place in `mappings`, or NO_SLOT. */
static size_t index_find(const void *start)
{
    if (slot_count == 0)
        return NO_SLOT;
    for (size_t s = slot_of(start);; s = (s + 1) & (slot_count - 1)) {
        if (slots[s] == NO_SLOT || mappings[slots[s]].start == start)
            return slots[s];
    }
}

/* Room in the index for one more mapping than there are: 0, or -1 if
 * there is no memory for it (and nothing changed). */
static int index_room(void)
{
    if ((mapping_count + 1) * 2 <= slot_count)
        return 0;
    size_t count = slot_count ? slot_count * 2 : 64;
    size_t *more = malloc(count * sizeof *more);
    if (more == NULL)
        return -1;
    for (size_t s = 0; s < count; s++)
        more[s] = NO_SLOT;
    free(slots);
    slots = more;
    slot_count = count;
    for (size_t i = 0; i < mapping_count; i++) {
        size_t s = slot_of(mappings[i].start);
        while (slots[s] != NO_SLOT)
            s = (s + 1) & (slot_count - 1);
        slots[s] = i;
    }
    return 0;
}

/* Mapping `i`, just put in the list, put in the index (index_room first). */
static void index_add(size_t i)
{
    size_t s = slot_of(mappings[i].start);
    while (slots[s] != NO_SLOT)
        s = (s + 1) & (slot_count - 1);
    slots[s] = i;
}

/* Mapping `i` taken out of the list, the last moved into its place: the
 * index says so. */
static void index_remove(size_t i)
{
    size_t mask = slot_count - 1, last = mapping_count - 1;
    size_t hole = slot_of(mappings[i].start);
    while (slots[hole] != i)
        hole = (hole + 1) & mask;
    /* Those after it that the hole would cut off from their own slot
     * move back into it, so that every probe still reaches its mapping. */
    for (size_t s = (hole + 1) & mask; slots[s] != NO_SLOT; s = (s + 1) & mask) {
        size_t home = slot_of(mappings[slots[s]].start);
        int stays = hole <= s ? (hole < home && home <= s) : (hole < home || home <= s);
        if (!stays) {
            slots[hole] = slots[s];
            hole = s;
        }
    }
    slots[hole] = NO_SLOT;
    if (i != last) {
        size_t s = slot_of(mappings[last].start);
        while (slots[s] != last)
            s = (s + 1) & mask;
        slots[s] = i;
    }
}

/* Writes `length` bytes of shared mapping `m` from `from` back to its
 * file - only what came from the file: a mapping never makes the file
 * longer, as on Unix. 0, or -1 with errno. The caller holds the lock. */
static int write_back(const struct mapping *m, char *from, size_t length)
{
    if (m->fd < 0 || m->shared)
        return 0;
    char *start = m->start, *file_end = start + m->file_bytes;
    char *end = from + length < file_end ? from + length : file_end;
    while (from < end) {
        ssize_t n = pwrite(m->fd, from, (size_t)(end - from), m->offset + (from - start));
        if (n <= 0)
            return -1;
        from += n;
    }
    return 0;
}

/* At exit, every shared mapping still there goes back to its file, as
 * Unix's do when a program ends. */
static void write_all_back(void)
{
    pthread_mutex_lock(&lock);
    for (size_t i = 0; i < mapping_count; i++)
        write_back(&mappings[i], mappings[i].start, mappings[i].length);
    pthread_mutex_unlock(&lock);
}

#ifdef TAAJ_MMAP_TEST
/* mmap_test.c's look inside (built so only on the host): every mapping
 * found by the index at its own place, nothing else in it, no more than
 * half full - a miss would only be slow, as munmap and find_locked then
 * walk the list, so the calls alone cannot tell. */
int __taaj_mmap_index_ok(void)
{
    size_t used = 0;
    for (size_t s = 0; s < slot_count; s++) {
        if (slots[s] == NO_SLOT)
            continue;
        if (slots[s] >= mapping_count)
            return 0;
        used++;
    }
    if (used != mapping_count || used * 2 > slot_count)
        return 0;
    for (size_t i = 0; i < mapping_count; i++)
        if (index_find(mappings[i].start) != i)
            return 0;
    return 1;
}
#endif

/* Adds `m` to the list. 0, or -1 if there is no room. The caller holds
 * the lock. */
static int remember_locked(const struct mapping *m)
{
    if (index_room() != 0)
        return -1;
    if (mapping_count == mapping_room) {
        size_t room = mapping_room ? mapping_room * 2 : 16;
        struct mapping *more = realloc(mappings, room * sizeof *more);
        if (more == NULL)
            return -1;
        mappings = more;
        mapping_room = room;
    }
    mappings[mapping_count] = *m;
    index_add(mapping_count++);
    return 0;
}

/* The mapping `from` is in, or NULL. The caller holds the lock. */
static struct mapping *find_locked(const char *from)
{
    size_t at = index_find(from);
    if (at != NO_SLOT)
        return &mappings[at];
    for (size_t i = 0; i < mapping_count; i++) {
        const char *start = mappings[i].start;
        if (from >= start && from < start + mappings[i].length)
            return &mappings[i];
    }
    return NULL;
}

/* A private mapping of a regular file, read-only or writable (K201):
 * the file's bytes in a sealed memory object, mapped - copy-on-write if
 * writable, so a page takes memory of its own only once it is written.
 * The object is the file service's (J79) when it gives one: the same
 * for every program mapping the same bytes of the same file, unchanged
 * since, and counted against the service, not against them. Otherwise
 * it is this program's: the file read into it once. A second private
 * mapping of the same file at the same place, unchanged since, maps the
 * same object: its pages are shared until written. Either way the last
 * page has the file's bytes to its end, zeros past the file's, as on
 * Unix. MAP_FAILED with errno, or NULL if the file is not one to map
 * this way (the caller then copies, as for any other). */
static void *map_private(size_t rounded, int writable, int fd, off_t offset)
{
    struct stat st;
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode))
        return NULL;
    struct mapping m = {
        .length = rounded, .fd = -1, .offset = offset, .object = NO_OBJECT, .dev = st.st_dev,
        .ino = st.st_ino, .changed = st.st_mtim, .size = st.st_size, .writable = writable,
    };
    pthread_mutex_lock(&lock);
    for (size_t i = 0; i < mapping_count; i++) {
        struct mapping *o = &mappings[i];
        if (o->object != NO_OBJECT && o->dev == m.dev && o->ino == m.ino && o->size == m.size
            && o->changed.tv_sec == m.changed.tv_sec && o->changed.tv_nsec == m.changed.tv_nsec
            && o->offset == offset && o->length == rounded) {
            m.object = o->object;
            m.file_bytes = o->file_bytes;
            m.start = __taaj_object_map(m.object, writable);
            if (m.start == NULL || remember_locked(&m) != 0) {
                if (m.start != NULL)
                    __taaj_unmap(m.start);
                pthread_mutex_unlock(&lock);
                errno = ENOMEM;
                return MAP_FAILED;
            }
            pthread_mutex_unlock(&lock);
            return m.start;
        }
    }
    pthread_mutex_unlock(&lock);
    unsigned long long given, given_bytes;
    if (__taaj_file_map(fd, offset, rounded, &given, &given_bytes) == 0) {
        m.object = given;
        m.file_bytes = given_bytes;
        m.start = __taaj_object_map(m.object, writable);
        pthread_mutex_lock(&lock);
        if (m.start != NULL && remember_locked(&m) == 0) {
            pthread_mutex_unlock(&lock);
            return m.start;
        }
        pthread_mutex_unlock(&lock);
        /* Not mapped, or not remembered: this program's own copy instead. */
        if (m.start != NULL)
            __taaj_unmap(m.start);
        __taaj_object_close(m.object);
        m.object = NO_OBJECT;
    }
    char *fill = __taaj_object_begin(rounded, &m.object);
    if (fill == NULL) {
        errno = ENOMEM;
        return MAP_FAILED;
    }
    /* To the end of the last page - not only `length`: another mapping
     * of the same pages, longer but within them, is given this object.
     * From the file's start, the file service writes it into the object
     * itself, a few MiB an exchange (READ_INTO); pread takes one per
     * message - rustc's 68 MB of core's metadata, too big for MAP, took
     * 0.9 s that way (rustc-startup-1). pread goes on from wherever
     * that stopped - at the file's end it finds nothing, one exchange;
     * short of it (the service answered less), it reads the rest - and
     * does it all if READ_INTO could not be used. The object is new, so
     * what neither wrote is zeros: past the end of the file, as before.
     * But a READ_INTO that failed part way may have written some pieces
     * of a file that has since shrunk: then what pread did not reach is
     * zeroed here. */
    size_t got = 0;
    unsigned long long into;
    int failed = 0;
    if (offset == 0) {
        if (__taaj_file_read_into(fd, m.object, &into) == 0)
            got = into < rounded ? (size_t)into : rounded;
        else
            failed = 1;
    }
    while (got < rounded) {
        ssize_t n = pread(fd, fill + got, rounded - got, offset + (off_t)got);
        if (n < 0) {
            int why = errno;
            __taaj_unmap(fill);
            __taaj_object_close(m.object);
            errno = why;
            return MAP_FAILED;
        }
        if (n == 0)
            break; /* past the end of the file: zeros, as on Unix */
        got += (size_t)n;
    }
    if (failed && got < rounded)
        memset(fill + got, 0, rounded - got);
    m.file_bytes = got;
    m.start = __taaj_object_private(m.object, fill, writable);
    pthread_mutex_lock(&lock);
    if (m.start == NULL || remember_locked(&m) != 0) {
        pthread_mutex_unlock(&lock);
        if (m.start != NULL)
            __taaj_unmap(m.start);
        __taaj_object_close(m.object);
        errno = ENOMEM;
        return MAP_FAILED;
    }
    pthread_mutex_unlock(&lock);
    return m.start;
}

/* A shared mapping of a file (j79-shared-1): the file service's one
 * memory object of the file, from its start - every program mapping the
 * file shared maps the same pages, so a write through one is seen by all,
 * and by read() (the service writes the pages a mapping wrote - the
 * kernel marks them - to the file before it serves anything about it,
 * and puts a write() into them). Its pages are read in as they are
 * touched. Mapped whole, the mapping at `offset` inside it. A handle of
 * the file's channel is kept while the mapping lives (`hold`): the
 * service holds the object while the file is open here, and writes its
 * pages to the file when it closes. MAP_FAILED with errno; NULL where
 * there is no such object (another store, the service's room full): the
 * caller copies, as before. */
static void *map_shared(size_t rounded, int writable, int fd, off_t offset)
{
    unsigned long long handle, file_bytes, hold;
    int got = __taaj_file_share(fd, offset, rounded, writable, &handle, &file_bytes, &hold);
    if (got < 0)
        return NULL;
    if (got > 0) {
        errno = got;
        return MAP_FAILED;
    }
    char *base = __taaj_shm_map(handle, writable);
    struct mapping m = {
        .start = base != NULL ? base + offset : NULL, .length = rounded, .fd = -1, .offset = offset, .file_bytes = file_bytes,
        .object = handle, .size = -1, .writable = writable, .shared = 1, .base = base, .hold = hold,
    };
    pthread_mutex_lock(&lock);
    int failed = base == NULL || remember_locked(&m) != 0;
    pthread_mutex_unlock(&lock);
    if (failed) {
        if (base != NULL)
            __taaj_unmap(base);
        __taaj_object_close(handle);
        __taaj_object_close(hold);
        errno = ENOMEM;
        return MAP_FAILED;
    }
    return m.start;
}

/* A shared memory object shm_open gave (J59, shm.rs): MAP_SHARED maps
 * the object itself, whole - every program's mapping is the same
 * memory, so a write is seen by all at once and nothing is written
 * back. MAP_PRIVATE is a copy of its bytes as they are now. From its
 * start only (EINVAL), and no longer than its size rounded up to a page
 * (ENXIO). NULL if `fd` is not such a descriptor; MAP_FAILED with
 * errno if it is and the mapping cannot be made. */
static int remember(void *start, size_t length, int fd, off_t offset, size_t file_bytes, int anonymous);
static void *map_shm(size_t rounded, int protection, int flags, int fd, off_t offset)
{
    unsigned long long handle, size;
    int writable;
    int is = __taaj_shm_object(fd, &handle, &size, &writable);
    if (is == 0)
        return NULL;
    if (is < 0)
        return MAP_FAILED;
    size_t whole = (size_t)((size + PAGE - 1) / PAGE * PAGE);
    int why = 0;
    if (offset != 0)
        why = EINVAL;
    else if (rounded > whole)
        why = ENXIO;
    else if ((flags & MAP_SHARED) && (protection & PROT_WRITE) && !writable)
        why = EACCES;
    /* An object's mapping keeps what it was mapped with (mprotect):
     * shared, it is read, or read and written. */
    else if ((flags & MAP_SHARED) && !(protection & PROT_READ))
        why = EACCES;
    if (why) {
        __taaj_object_close(handle);
        errno = why;
        return MAP_FAILED;
    }
    int write = (flags & MAP_SHARED) && (protection & PROT_WRITE);
    char *seen = __taaj_shm_map(handle, write);
    if (seen == NULL) {
        __taaj_object_close(handle);
        errno = ENOMEM;
        return MAP_FAILED;
    }
    if (flags & MAP_PRIVATE) {
        /* The bytes as they are, in memory of this program's own. */
        char *copy = __taaj_reserve(rounded);
        if (copy != NULL)
            memcpy(copy, seen, rounded);
        __taaj_unmap(seen);
        __taaj_object_close(handle);
        if (copy == NULL) {
            errno = ENOMEM;
            return MAP_FAILED;
        }
        if (access_for(protection) != 2 && __taaj_protect(copy, rounded, access_for(protection)) != 0) {
            why = errno;
            __taaj_unmap(copy);
            errno = why;
            return MAP_FAILED;
        }
        if (remember(copy, rounded, -1, 0, 0, 0) != 0) {
            __taaj_unmap(copy);
            errno = ENOMEM;
            return MAP_FAILED;
        }
        return copy;
    }
    /* Kept as an object's mapping, of the length asked for (rounded to
     * pages), as a file's private mapping is: munmap of that length - or
     * more - takes it whole and closes this mapping's own copy of the
     * handle. Recorded as the object's whole size, a munmap of what mmap
     * was asked for left it mapped for good (the review of shm-idl-1).
     * A size of -1, which no file has, keeps map_private from sharing
     * it. */
    struct mapping m = { .start = seen, .length = rounded, .fd = -1, .object = handle, .size = -1, .writable = write };
    pthread_mutex_lock(&lock);
    int failed = remember_locked(&m);
    pthread_mutex_unlock(&lock);
    if (failed) {
        __taaj_unmap(seen);
        __taaj_object_close(handle);
        errno = ENOMEM;
        return MAP_FAILED;
    }
    return seen;
}

/* The object behind a mapping going: its handle is closed unless
 * another mapping still has it. The caller holds the lock, and has
 * taken `object`'s mapping out of the list. */
static void object_gone_locked(unsigned long long object)
{
    if (object == NO_OBJECT)
        return;
    for (size_t i = 0; i < mapping_count; i++)
        if (mappings[i].object == object)
            return;
    __taaj_object_close(object);
}

static int remember(void *start, size_t length, int fd, off_t offset, size_t file_bytes, int anonymous)
{
    pthread_mutex_lock(&lock);
    int result = index_room();
    if (result == 0 && mapping_count == mapping_room) {
        size_t room = mapping_room ? mapping_room * 2 : 16;
        struct mapping *more = realloc(mappings, room * sizeof *more);
        if (more == NULL)
            result = -1;
        else {
            mappings = more;
            mapping_room = room;
        }
    }
    if (result == 0) {
        mappings[mapping_count].start = start;
        mappings[mapping_count].length = length;
        mappings[mapping_count].fd = fd;
        mappings[mapping_count].offset = offset;
        mappings[mapping_count].file_bytes = file_bytes;
        mappings[mapping_count].object = NO_OBJECT;
        mappings[mapping_count].anonymous = anonymous;
        mappings[mapping_count].shared = 0;
        mappings[mapping_count].base = NULL;
        mappings[mapping_count].hold = 0;
        index_add(mapping_count++);
    }
    pthread_mutex_unlock(&lock);
    return result;
}

static void register_write_all_back(void)
{
    atexit(write_all_back);
}

void *mmap(void *address, size_t length, int protection, int flags, int fd, off_t offset)
{
    (void)address; /* a hint only, without MAP_FIXED */
    if (length == 0 || (flags & MAP_FIXED) || offset < 0 || offset % PAGE != 0
        || !(flags & (MAP_SHARED | MAP_PRIVATE))) {
        errno = EINVAL;
        return MAP_FAILED;
    }
    /* Code made at run time (jit-1, sys/mman.h): only anonymous private
     * memory, never writable too, and only in a program given "jit". */
    int anonymous = (flags & MAP_ANONYMOUS) && (flags & MAP_PRIVATE);
    if ((protection & PROT_EXEC) && (!anonymous || (protection & PROT_WRITE) || !__taaj_has_jit())) {
        errno = EACCES;
        return MAP_FAILED;
    }
    size_t rounded = (length + PAGE - 1) / PAGE * PAGE;
    if (rounded < length) {
        errno = ENOMEM;
        return MAP_FAILED;
    }
    if (!(flags & MAP_ANONYMOUS)) {
        void *mapped = map_shm(rounded, protection, flags, fd, offset);
        if (mapped != NULL)
            return mapped;
    }
    /* A file, shared: the file service's object of it (j79-shared-1). */
    if (!(flags & MAP_ANONYMOUS) && (flags & MAP_SHARED) && (protection & PROT_READ)) {
        void *mapped = map_shared(rounded, (protection & PROT_WRITE) != 0, fd, offset);
        if (mapped != NULL)
            return mapped;
    }
    /* A file, privately, read or read and written: copy-on-write over
     * the file's bytes (K201). */
    if (!(flags & MAP_ANONYMOUS) && (flags & MAP_PRIVATE) && (protection & PROT_READ)) {
        void *mapped = map_private(rounded, (protection & PROT_WRITE) != 0, fd, offset);
        if (mapped != NULL)
            return mapped;
    }
    char *memory = __taaj_reserve(rounded);
    if (memory == NULL) {
        errno = ENOMEM;
        return MAP_FAILED;
    }
    size_t got = 0;
    if (!(flags & MAP_ANONYMOUS)) {
        /* Read through the descriptor and put its place back, so that
         * mapping a file does not move where the program reads it. The
         * pages read into are touched, and so taken; the rest of the
         * mapping - past the end of the file - stays untouched zeros. */
        off_t was = lseek(fd, 0, SEEK_CUR);
        if (was < 0 || lseek(fd, offset, SEEK_SET) < 0) {
            int why = errno;
            __taaj_unmap(memory);
            errno = why == ESPIPE ? ENODEV : why;
            return MAP_FAILED;
        }
        while (got < length) {
            ssize_t n = read(fd, memory + got, length - got);
            if (n < 0) {
                int why = errno;
                lseek(fd, was, SEEK_SET);
                __taaj_unmap(memory);
                errno = why;
                return MAP_FAILED;
            }
            if (n == 0)
                break; /* past the end of the file: zeros, as on Unix */
            got += (size_t)n;
        }
        lseek(fd, was, SEEK_SET);
    }
    /* Read-only or out of reach, once filled: the file was read in
     * while the pages could still be written. Or code (jit-1): zeros,
     * which stay out of reach for running until written - and they
     * cannot be - so of little use, but what was asked. */
    if ((protection & PROT_EXEC) && __taaj_protect_code(memory, rounded) != 0) {
        int why = errno;
        __taaj_unmap(memory);
        errno = why;
        return MAP_FAILED;
    }
    if (!(protection & PROT_EXEC) && access_for(protection) != 2 && __taaj_protect(memory, rounded, access_for(protection)) != 0) {
        int why = errno;
        __taaj_unmap(memory);
        errno = why;
        return MAP_FAILED;
    }
    /* Shared and writable: what the program writes goes back to the
     * file (msync, munmap, exit), through a descriptor of the mapping's
     * own - the program may close its own. */
    int shared = -1;
    if (!(flags & MAP_ANONYMOUS) && (flags & MAP_SHARED) && (protection & PROT_WRITE)) {
        shared = dup(fd);
        if (shared < 0) {
            int why = errno;
            __taaj_unmap(memory);
            errno = why;
            return MAP_FAILED;
        }
        static pthread_once_t once = PTHREAD_ONCE_INIT;
        pthread_once(&once, register_write_all_back);
    }
    if (remember(memory, rounded, shared, offset, got, anonymous) != 0) {
        if (shared >= 0)
            close(shared);
        __taaj_unmap(memory);
        errno = ENOMEM;
        return MAP_FAILED;
    }
    return memory;
}

int munmap(void *address, size_t length)
{
    if (length == 0 || (size_t)address % PAGE != 0) {
        errno = EINVAL;
        return -1;
    }
    char *from = address;
    size_t rounded = (length + PAGE - 1) / PAGE * PAGE;
    pthread_mutex_lock(&lock);
    /* A mapping's start, by the index; else the one `from` is in. */
    size_t at = index_find(from);
    for (size_t i = at != NO_SLOT ? at : 0; i < mapping_count; i++) {
        char *start = mappings[i].start, *end = start + mappings[i].length;
        if (from < start || from >= end)
            continue;
        if (from == start && rounded >= mappings[i].length) {
            write_back(&mappings[i], start, mappings[i].length);
            /* Unmapped before its hold closes: the service writes a
             * shared object's pages to the file when that closes - every
             * write through this mapping is in them by then. A mapping
             * with a frozen page (webkit-1) the kernel keeps: so does
             * the list, and munmap fails. */
            if (__taaj_unmap(mappings[i].base != NULL ? mappings[i].base : address) != 0 && errno == EACCES) {
                pthread_mutex_unlock(&lock);
                return -1;
            }
            if (mappings[i].fd >= 0)
                close(mappings[i].fd);
            if (mappings[i].shared)
                __taaj_object_close(mappings[i].hold);
            unsigned long long object = mappings[i].object;
            index_remove(i);
            mappings[i] = mappings[--mapping_count];
            object_gone_locked(object);
        } else if (mappings[i].object != NO_OBJECT) {
            /* Part of a private mapping of a file (K201): it stays, as
             * it was, until the whole is unmapped - an object's mapping
             * goes whole (sys/mman.h). */
        } else {
            /* Part of one: written back if it is shared, then its memory
             * goes back, and it is put out of reach, as an unmapped page
             * would be; the address space stays reserved until the whole
             * is unmapped (sys/mman.h). */
            size_t part = rounded < (size_t)(end - from) ? rounded : (size_t)(end - from);
            write_back(&mappings[i], from, part);
            /* Frozen pages (webkit-1) keep their bytes and their access:
             * the kernel refuses the whole part, and so does munmap. */
            if (__taaj_discard(from, part) != 0 && errno == EACCES) {
                pthread_mutex_unlock(&lock);
                return -1;
            }
            __taaj_protect(from, part, 0);
        }
        break;
    }
    pthread_mutex_unlock(&lock);
    /* Not a mapping's start: POSIX lets unmapping what is not mapped
     * succeed; but memory mmap never gave is not this one's to free. */
    return 0;
}

/* Anonymous private read-write memory whose start is a multiple of
 * `alignment` (webkit-1, sys/mman.h): one reservation of the kernel,
 * aligned there - no bigger mapping trimmed down. Remembered as mmap's
 * anonymous memory is, so munmap, mprotect and madvise take it. */
void *taaj_mmap_aligned(size_t length, size_t alignment)
{
    if (length == 0 || alignment < PAGE || (alignment & (alignment - 1)) != 0
        || (unsigned long long)alignment > TAAJ_MMAP_ALIGN_MAX) {
        errno = EINVAL;
        return MAP_FAILED;
    }
    size_t rounded = (length + PAGE - 1) / PAGE * PAGE;
    if (rounded < length) {
        errno = ENOMEM;
        return MAP_FAILED;
    }
    char *memory = __taaj_reserve_aligned(rounded, alignment);
    if (memory == NULL) {
        errno = ENOMEM;
        return MAP_FAILED;
    }
    if (remember(memory, rounded, -1, 0, 0, 1) != 0) {
        __taaj_unmap(memory);
        errno = ENOMEM;
        return MAP_FAILED;
    }
    return memory;
}

/* The pages of `address..address+length` read-only (PROT_READ) or out of
 * reach (PROT_NONE) for good (webkit-1, sys/mman.h): MEMORY_PROTECT with
 * FROZEN. Whole pages only - nothing rounded, so nothing beyond what was
 * asked is frozen. */
int taaj_freeze(void *address, size_t length, int protection)
{
    if ((protection != PROT_READ && protection != PROT_NONE) || length == 0 || (size_t)address % PAGE != 0
        || length % PAGE != 0) {
        errno = EINVAL;
        return -1;
    }
    return __taaj_freeze(address, length, protection == PROT_READ);
}

int mprotect(void *address, size_t length, int protection)
{
    /* Never writable and executable at once (jit-1); code only in a
     * program given "jit". */
    if ((protection & PROT_EXEC) && ((protection & PROT_WRITE) || !__taaj_has_jit())) {
        errno = EACCES;
        return -1;
    }
    if ((size_t)address % PAGE != 0) {
        errno = EINVAL;
        return -1;
    }
    if (length == 0)
        return 0;
    size_t rounded = (length + PAGE - 1) / PAGE * PAGE;
    if (rounded < length) {
        errno = ENOMEM;
        return -1;
    }
    /* A private mapping of a file (K201) keeps what it was mapped with:
     * asked for that, nothing to do; for anything else, refused. */
    pthread_mutex_lock(&lock);
    struct mapping *m = find_locked(address);
    /* Code (jit-1): from anonymous private memory only - an mmap of it,
     * or memory no mmap made (malloc's, a thread's stack: the kernel
     * says whether it is reserved memory). Never a file's mapping, its
     * copy, or a shared object. Then the kernel's READ_EXECUTE, which
     * keeps the rest of the rule: from readable pages, one way. */
    if (protection & PROT_EXEC) {
        int refused = m != NULL && !(m->object == NO_OBJECT && m->anonymous);
        pthread_mutex_unlock(&lock);
        if (refused) {
            errno = EACCES;
            return -1;
        }
        return __taaj_protect_code(address, rounded);
    }
    if (m != NULL && m->object != NO_OBJECT) {
        int same = access_for(protection) == (m->writable ? 2 : 1);
        pthread_mutex_unlock(&lock);
        if (same)
            return 0;
        errno = EACCES;
        return -1;
    }
    pthread_mutex_unlock(&lock);
    /* The kernel checks the rest: whole pages of reserved memory, all
     * in one piece - what mmap gives, and what malloc and the thread
     * stacks are made of. */
    return __taaj_protect(address, rounded, access_for(protection));
}

int msync(void *address, size_t length, int flags)
{
    /* MS_ASYNC is done at once too for a copy; MS_INVALIDATE has nothing
     * to drop. */
    if ((size_t)address % PAGE != 0) {
        errno = EINVAL;
        return -1;
    }
    char *from = address;
    int result = 0;
    pthread_mutex_lock(&lock);
    size_t i = 0;
    for (; i < mapping_count; i++) {
        char *start = mappings[i].start, *end = start + mappings[i].length;
        if (from >= start && from < end) {
            size_t part = length < (size_t)(end - from) ? length : (size_t)(end - from);
            /* The file service's object (j79-shared-1): the file already
             * reads what was written; MS_SYNC puts it on the disk - the
             * service writes the dirty pages to the file before it
             * answers - and is told if some could not be written. */
            if (mappings[i].shared) {
                int failed = (flags & MS_ASYNC) ? 0 : __taaj_hold_sync(mappings[i].hold);
                if (failed != 0) {
                    errno = failed;
                    result = -1;
                }
            } else if (write_back(&mappings[i], from, part) != 0)
                result = -1; /* errno from pwrite */
            break;
        }
    }
    if (i == mapping_count) {
        errno = ENOMEM; /* not mapped */
        result = -1;
    }
    pthread_mutex_unlock(&lock);
    return result;
}

int madvise(void *address, size_t length, int advice)
{
    if ((size_t)address % PAGE != 0) {
        errno = EINVAL;
        return -1;
    }
    if (advice != MADV_DONTNEED || length == 0)
        return 0; /* the others are hints, and there is nothing to tune */
    /* A private mapping of a file (K201): its pages are kept; Linux
     * would read the file's bytes back into them, so what the program
     * wrote there would be lost - here it is kept. */
    pthread_mutex_lock(&lock);
    struct mapping *m = find_locked(address);
    int object = m != NULL && m->object != NO_OBJECT;
    pthread_mutex_unlock(&lock);
    if (object)
        return 0;
    size_t rounded = (length + PAGE - 1) / PAGE * PAGE;
    return __taaj_discard(address, rounded);
}

int posix_madvise(void *address, size_t length, int advice)
{
    return madvise(address, length, advice);
}

/* __clear_cache(start, end): makes code just written to memory safe to
 * run - on AArch64 the instruction cache must be told. Normally the
 * compiler's runtime library has it; LLVM calls it after changing a
 * mapping's protection (sys::Memory::protectMappedMemory). On TheTaaJ
 * code written at run time becomes runnable only through mprotect's
 * PROT_EXEC (jit-1), and the kernel makes the caches right there - on
 * every CPU, before the pages can be run - as it does for the code it
 * loads. Nothing is left to do here. */
void __clear_cache(void *start, void *end)
{
    (void)start;
    (void)end;
}
