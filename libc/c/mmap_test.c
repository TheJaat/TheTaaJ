/* mmap_test.c - mmap.c's list of mappings and its index (mem-fast-2),
 * on the host.
 *
 * mmap.c is compiled for the host as it is and its names changed in
 * the object file (objcopy: taaj_mmap for mmap, test_mutex_lock for
 * pthread_mutex_lock), so that it sits in one program with the host's
 * own; the kernel calls it makes (__taaj_reserve and the rest) are this
 * file's, and only record what they were asked. No memory is mapped:
 * the addresses handed out are made up, and handed out again once
 * unmapped, as the kernel does - so a stale entry in the index would
 * find a mapping that is gone.
 *
 * Thousands of anonymous mappings, private and shared, made and unmapped
 * in a random order - the index grown again and again, slots emptied
 * and filled - and each time:
 *   munmap of a whole mapping       unmaps it, by its start, once
 *   munmap of a page inside one     gives that page back (discard,
 *                                   protect), unmaps nothing
 *   munmap of what is not mapped    asks the kernel nothing
 *   mprotect(PROT_EXEC) anywhere    refused in a shared one, which it
 *   in a mapping                    finds - from its start or inside -
 *                                   and allowed in a private one or
 *                                   where nothing is mapped
 * against a list of what is mapped kept here. And the index itself,
 * looked into (mmap.c built with TAAJ_MMAP_TEST): every mapping found at
 * its place, nothing stale - a miss would only make a call slow, which
 * the calls alone cannot show.
 */
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>

void *taaj_mmap(void *address, size_t length, int protection, int flags, int fd, long offset);
int taaj_munmap(void *address, size_t length);
int taaj_mprotect(void *address, size_t length, int protection);
int __taaj_mmap_index_ok(void);

#define PAGE 4096UL
#define MOST 3000
#define SPACE (1UL << 40)

static int failures;

static void check(int ok, const char *what, unsigned long at)
{
    if (!ok) {
        failures++;
        if (failures < 20)
            fprintf(stderr, "FAIL: %s (%#lx)\n", what, at);
    }
}

/* mmap.c's lock: one thread here. */
int test_mutex_lock(void *mutex)
{
    (void)mutex;
    return 0;
}

int test_mutex_unlock(void *mutex)
{
    (void)mutex;
    return 0;
}

int test_once(int *once, void (*first)(void))
{
    if (!*once) {
        *once = 1;
        first();
    }
    return 0;
}

/* The made-up address space: page-sized slots, each mapping taking its
 * pages and a guard from the lowest free run, as the kernel's first fit
 * does - freed runs are given out again. */
static unsigned char used[SPACE / PAGE / 4096];
static unsigned long base = 0x100000000UL;

static int page_used(unsigned long n)
{
    return n < sizeof used && used[n];
}

void *__taaj_reserve(size_t size)
{
    unsigned long pages = (size + PAGE - 1) / PAGE + 1;
    for (unsigned long n = 0; n + pages <= sizeof used; n++) {
        unsigned long k = 0;
        while (k < pages && !page_used(n + k))
            k++;
        if (k == pages) {
            memset(used + n, 1, pages);
            return (void *)(base + n * PAGE);
        }
        n += k;
    }
    return NULL;
}

/* What the kernel was last asked. */
static unsigned long unmapped, unmaps, discarded, discards;
static unsigned long sizes[sizeof used];

int __taaj_unmap(void *start)
{
    unsigned long n = ((unsigned long)start - base) / PAGE;
    unmaps++;
    unmapped = (unsigned long)start;
    memset(used + n, 0, sizes[n] / PAGE + 1);
    return 0;
}

int __taaj_discard(void *start, size_t length)
{
    (void)length;
    discards++;
    discarded = (unsigned long)start;
    return 0;
}

int __taaj_protect(void *start, size_t length, int access)
{
    (void)start;
    (void)length;
    (void)access;
    return 0;
}

int __taaj_protect_code(void *start, size_t length)
{
    (void)start;
    (void)length;
    return 0;
}

int __taaj_has_jit(void)
{
    return 1;
}

/* Never asked for anonymous memory: a call is a failure. */
#define NEVER(name)                                                                                                    \
    int name(void)                                                                                                     \
    {                                                                                                                  \
        check(0, #name " asked", 0);                                                                                   \
        return -1;                                                                                                     \
    }
NEVER(__taaj_file_map)
NEVER(__taaj_file_read_into)
NEVER(__taaj_file_share)
NEVER(__taaj_hold_sync)
NEVER(__taaj_object_begin)
NEVER(__taaj_object_close)
NEVER(__taaj_object_map)
NEVER(__taaj_object_private)
NEVER(__taaj_shm_map)

int __taaj_shm_object(int fd, unsigned long long *handle, unsigned long long *size, int *writable)
{
    (void)fd;
    (void)handle;
    (void)size;
    (void)writable;
    return 0;
}

/* What is mapped, as this test sees it. */
static struct {
    unsigned long start, length;
    int shared;
} live[MOST];
static int count;

static unsigned long seed = 0x2545F4914F6CDD1DUL;

static unsigned long next(unsigned long below)
{
    seed ^= seed << 13;
    seed ^= seed >> 7;
    seed ^= seed << 17;
    return seed % below;
}

static void map_one(void)
{
    unsigned long length = (1 + next(next(8) == 0 ? 64 : 3)) * PAGE;
    int shared = next(3) == 0;
    int flags = (shared ? MAP_SHARED : MAP_PRIVATE) | MAP_ANONYMOUS;
    char *at = taaj_mmap(NULL, length, PROT_READ | PROT_WRITE, flags, -1, 0);
    check(at != MAP_FAILED, "mmap", length);
    if (at == MAP_FAILED)
        return;
    sizes[((unsigned long)at - base) / PAGE] = length;
    live[count].start = (unsigned long)at;
    live[count].length = length;
    live[count].shared = shared;
    count++;
}

static void unmap_one(int n)
{
    unsigned long before = unmaps;
    check(taaj_munmap((void *)live[n].start, live[n].length) == 0, "munmap", live[n].start);
    check(unmaps == before + 1 && unmapped == live[n].start, "munmap unmaps it by its start", live[n].start);
    live[n] = live[--count];
}

/* A page inside a mapping, given back: the mapping stays. */
static void unmap_inside(int n)
{
    if (live[n].length < 2 * PAGE)
        return;
    unsigned long page = live[n].start + PAGE * (1 + next(live[n].length / PAGE - 1));
    unsigned long before = unmaps, given = discards;
    check(taaj_munmap((void *)page, PAGE) == 0, "munmap inside", page);
    check(unmaps == before && discards == given + 1 && discarded == page, "a page inside given back, nothing unmapped", page);
}

/* Found from its start or from inside: refused for a shared one. */
static void find(int n)
{
    unsigned long at = live[n].start + (next(2) ? 0 : PAGE * next(live[n].length / PAGE));
    errno = 0;
    int got = taaj_mprotect((void *)at, PAGE, PROT_READ | PROT_EXEC);
    if (live[n].shared)
        check(got == -1 && errno == EACCES, "a shared mapping found", at);
    else
        check(got == 0, "a private mapping allowed", at);
}

/* Where nothing is mapped: the guard after a mapping, or a gone one's
 * start before its addresses are given out again. */
static void find_nothing(unsigned long at)
{
    unsigned long before = unmaps, given = discards;
    check(taaj_mprotect((void *)at, PAGE, PROT_READ | PROT_EXEC) == 0, "nothing found where nothing is", at);
    check(taaj_munmap((void *)at, PAGE) == 0 && unmaps == before && discards == given, "nothing unmapped where nothing is", at);
}

int main(void)
{
    for (int round = 0; round < 6; round++) {
        /* Up to many, down to few, and up again. */
        int high = round % 2 ? MOST : 300;
        for (int step = 0; step < 40000; step++) {
            if (step % 61 == 0)
                check(__taaj_mmap_index_ok(), "the index has every mapping at its place, and nothing else", (unsigned long)step);
            int grow = count < high && (count < 8 || next(100) < 55);
            if (grow) {
                map_one();
            } else if (count > 0) {
                int n = (int)next((unsigned long)count);
                unsigned long start = live[n].start, length = live[n].length;
                unmap_one(n);
                find_nothing(start);
                (void)length;
            }
            if (count > 0) {
                int n = (int)next((unsigned long)count);
                switch (next(4)) {
                case 0:
                    unmap_inside(n);
                    break;
                case 1:
                    find_nothing(live[n].start + live[n].length);
                    break;
                default:
                    find(n);
                }
            }
        }
        /* Every one still there is found. */
        for (int n = 0; n < count; n++)
            find(n);
        check(__taaj_mmap_index_ok(), "the index after a round", (unsigned long)round);
        while (round == 5 && count > 0)
            unmap_one((int)next((unsigned long)count));
    }
    if (failures) {
        fprintf(stderr, "mmap-test: %d failures\n", failures);
        return 1;
    }
    printf("mmap-test: the list and its index agree with every call\n");
    return 0;
}
