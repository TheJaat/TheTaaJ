/* heapswapc: a C program's heap made of swap (K208).
 *
 *   heapswapc [MIB]
 *   TAAJ_HEAP=reserved heapswapc [MIB]
 *
 * MIB MiB (32 if not said) asked of malloc in blocks of 256 KiB, every
 * page given its own number, then every page read back. Its heap's
 * regions are swapd's paged memory - by default since swap-default-1,
 * with "swap" among its names - or, with TAAJ_HEAP=reserved in its
 * environment, reserved memory. Which it was is said: the regions of
 * each kind, from libc (__taaj_heap_regions).
 */
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

/* libc's (libc/src/memory.rs): swap pieces, reserved regions, sessions. */
void __taaj_heap_regions(unsigned long long out[3]);

#define BLOCK (256 * 1024)
/* A word on each page of this machine's (K161): asked, not 4096. */
#define PAGE ((size_t)sysconf(_SC_PAGESIZE))

int main(int argc, char **argv) {
    long mib = argc > 1 ? atol(argv[1]) : 32;
    if (mib < 1 || mib > 1024) {
        fprintf(stderr, "usage: heapswapc [MIB], 1 to 1024\n");
        return 2;
    }
    size_t count = (size_t)mib * (1024 * 1024 / BLOCK);
    unsigned long **blocks = malloc(count * sizeof *blocks);
    if (!blocks) {
        printf("heapswapc: no memory\n");
        return 1;
    }
    for (size_t i = 0; i < count; i++) {
        blocks[i] = malloc(BLOCK);
        if (!blocks[i]) {
            printf("heapswapc: no memory after %zu blocks\n", i);
            return 1;
        }
        for (size_t page = 0; page < BLOCK / PAGE; page++)
            blocks[i][page * (PAGE / sizeof(unsigned long))] = i * 1000 + page;
    }
    size_t wrong = 0;
    for (size_t i = 0; i < count; i++)
        for (size_t page = 0; page < BLOCK / PAGE; page++)
            if (blocks[i][page * (PAGE / sizeof(unsigned long))] != i * 1000 + page)
                wrong++;
    if (wrong)
        printf("heapswapc: %ld MiB of heap from malloc: %zu pages WRONG\n", mib, wrong);
    else
        printf("heapswapc: %ld MiB of heap from malloc: every page as written\n", mib);
    unsigned long long regions[3] = {0, 0, 0};
    __taaj_heap_regions(regions);
    printf("heapswapc: %llu swap pieces, %llu reserved regions, %llu sessions\n", regions[0], regions[1], regions[2]);
    for (size_t i = 0; i < count; i++)
        free(blocks[i]);
    free(blocks);
    return wrong != 0;
}
