/* dynbig - a program linked with a big shared library, libbig.so (6 MiB
 * of constants), for dynpaged-test (j29-paged-2).
 *
 * Linked with libc.so and libbig.so (LIBC_SO_PROGRAMS): imaged links it
 * ahead of time, and its image is composed of libbig.so's pages as they
 * are in its package - read only when touched, never copied.
 *
 *   dynbig            reads every 37th page of libbig's table, then its
 *                     marker
 *   dynbig time       the same pages, not the marker (dynpaged-test's
 *                     timed runs: the marker's page stays unread in the
 *                     object they share with `dynbig wait`'s)
 *   dynbig wait FILE  reads every 37th page of the table's first half,
 *                     says "dynbig: started", waits at most 120 s for
 *                     FILE (dynpaged-test writes it after `pkg add` has
 *                     put libbig's second version in use), then reads
 *                     the marker and every 37th page of the second half
 *                     18 pages on - pages nobody read before, past the
 *                     15 read ahead with each page the others read, so
 *                     each is asked of packages after the upgrade, from
 *                     the first version's package it holds
 *   dynbig late LIB    reads every 37th page, then loads LIB later
 *                     (dlopen; liblatedep.so in dynpaged-test, k261-rest-1)
 *                     and calls its dep_add: imaged links it against this
 *                     program's image, which holds libbig.so's file pages
 *                     and cannot be mapped - it reads it - then the marker
 *
 * Then "dynbig: marker N, R of its P table pages read, W words wrong, in
 * T us" (N "not read" for `time`; T the reading's time, the wait left
 * out), exit 0 if no word was wrong and the marker was 1 or 2, else 1. */
#include <dlfcn.h>
#include <stdio.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

unsigned long big_pages(void);
unsigned long big_marker_page(void);
long big_check(unsigned long first, unsigned long end, unsigned long stride, unsigned long *read);
int big_marker(void);

#define STRIDE 37

static long long now_us(void)
{
    struct timespec at;
    clock_gettime(CLOCK_MONOTONIC, &at);
    return (long long)at.tv_sec * 1000000 + at.tv_nsec / 1000;
}

int main(int argc, char **argv)
{
    unsigned long pages = big_pages();
    unsigned long read = 0;
    long wrong = 0;
    int marker = -1;
    long long started = now_us(), took = 0;
    if (argc == 3 && strcmp(argv[1], "wait") == 0) {
        wrong += big_check(0, pages / 2, STRIDE, &read);
        took = now_us() - started;
        printf("dynbig: started\n");
        fflush(stdout);
        int waited = 0;
        while (access(argv[2], F_OK) != 0) {
            if (++waited > 1200) {
                printf("dynbig: %s never came\n", argv[2]);
                return 1;
            }
            usleep(100000);
        }
        started = now_us();
        marker = big_marker();
        /* The first page at or past the half that is 18 past a multiple
         * of STRIDE: the others read 0, 37, ... and 15 after each. */
        unsigned long later = pages / 2 + (STRIDE + STRIDE / 2 - pages / 2 % STRIDE) % STRIDE;
        wrong += big_check(later, pages, STRIDE, &read);
        took += now_us() - started;
    } else if (argc == 3 && strcmp(argv[1], "late") == 0) {
        wrong += big_check(0, pages, STRIDE, &read);
        void *library = dlopen(argv[2], RTLD_NOW);
        if (library == NULL) {
            printf("dynbig: dlopen(\"%s\") failed: %s\n", argv[2], dlerror());
            return 1;
        }
        int (*add)(int) = (int (*)(int))dlsym(library, "dep_add");
        int sum = add == NULL ? -1 : add(41);
        printf("dynbig: %s loaded later: dep_add(41) = %d\n", argv[2], sum);
        if (sum != 42)
            return 1;
        marker = big_marker();
        took = now_us() - started;
    } else if (argc == 1 || (argc == 2 && strcmp(argv[1], "time") == 0)) {
        wrong += big_check(0, pages, STRIDE, &read);
        if (argc == 1)
            marker = big_marker();
        took = now_us() - started;
    } else {
        fprintf(stderr, "usage: dynbig [time | wait FILE | late LIBRARY]\n");
        return 2;
    }
    char said[16];
    if (marker < 0)
        snprintf(said, sizeof said, "not read");
    else
        snprintf(said, sizeof said, "%d", marker);
    printf("dynbig: marker %s, %lu of its %lu table pages read, %ld words wrong, in %lld us\n", said, read, pages, wrong, took);
    return wrong == 0 && marker != 0 ? 0 : 1;
}
