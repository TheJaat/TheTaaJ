/* dynwait - a dynamic program that runs on while libc's package is
 * upgraded under it (K216 step 7, shlib-13).
 *
 * Linked with libc.so (LIBC_SO_PROGRAMS): imaged links it ahead of time,
 * and its image is composed of that libc.so's pages. It says it started,
 * then waits - using no more of libc than the wait - until the file
 * named by its argument exists: imaged-restart-test writes it
 * after `pkg add` has put a new libc package in use. Then it uses parts
 * of libc it had not touched yet (formatting, sorting, the heap), whose
 * pages are still the old libc.so's: the kernel holds them for every
 * program started from the old image, whatever /system/lib now says.
 *
 *   dynwait FILE   says "dynwait: started", waits at most 120 s for
 *                  FILE, then "dynwait: still right after the upgrade",
 *                  exit 0; "dynwait: FILE never came", exit 1; or which
 *                  check failed, exit 1 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int by_value(const void *a, const void *b) {
    return *(const int *)a - *(const int *)b;
}

int main(int argc, char **argv) {
    if (argc != 2) {
        fprintf(stderr, "usage: dynwait FILE\n");
        return 2;
    }
    printf("dynwait: started\n");
    fflush(stdout);
    /* At most 120 s, in tenths of a second. */
    int waited = 0;
    while (access(argv[1], F_OK) != 0) {
        if (++waited > 1200) {
            printf("dynwait: %s never came\n", argv[1]);
            return 1;
        }
        usleep(100000);
    }
    /* What it had not used before the upgrade. */
    int values[] = {42, 7, 19, 3};
    qsort(values, 4, sizeof values[0], by_value);
    char *line = malloc(64);
    if (line == NULL) {
        printf("dynwait: FAILED: malloc\n");
        return 1;
    }
    snprintf(line, 64, "%d %d %d %d", values[0], values[1], values[2], values[3]);
    if (strcmp(line, "3 7 19 42") != 0 || strlen(line) != 9) {
        printf("dynwait: FAILED: \"%s\"\n", line);
        free(line);
        return 1;
    }
    free(line);
    printf("dynwait: still right after the upgrade\n");
    return 0;
}
