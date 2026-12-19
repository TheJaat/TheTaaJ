/* heapswapc: a C program's heap made of swap (K208).
 *
 *   TAAJ_HEAP=swap heapswapc [MIB]
 *
 * MIB MiB (32 if not said) asked of malloc in blocks of 256 KiB, every
 * page given its own number, then every page read back. With
 * TAAJ_HEAP=swap in its environment (and "uses swap" in its manifest)
 * the heap's regions are swapd's paged memory, and swapd says so in the
 * log; without it, reserved memory as always.
 */
#include <stdio.h>
#include <stdlib.h>

#define BLOCK (256 * 1024)
#define PAGE 4096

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
    for (size_t i = 0; i < count; i++)
        free(blocks[i]);
    free(blocks);
    return wrong != 0;
}
