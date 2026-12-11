/* cread - reads a file whole, the two ways a C program reads a big file
 * (fread-big-1, journal entry NNN): built for cpbig64-test alone.
 *
 *   cread fread FILE   one fread of the whole file into a buffer as big:
 *                      past the stream's buffer, straight into the caller's
 *   cread read FILE    read() of 1 MiB at a time
 *
 * Says how many bytes and their FNV-1a hash, so the test can compare them
 * with the file's on the host. */
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#define CALL (1024 * 1024)

static uint64_t fnv(const unsigned char *bytes, size_t count, uint64_t hash)
{
    for (size_t i = 0; i < count; i++) {
        hash ^= bytes[i];
        hash *= 0x100000001b3ULL;
    }
    return hash;
}

int main(int argc, char **argv)
{
    if (argc != 3 || (strcmp(argv[1], "fread") != 0 && strcmp(argv[1], "read") != 0)) {
        fprintf(stderr, "usage: cread fread|read FILE\n");
        return 2;
    }
    struct stat about;
    if (stat(argv[2], &about) != 0) {
        perror(argv[2]);
        return 1;
    }
    size_t size = (size_t)about.st_size;
    uint64_t hash = 0xcbf29ce484222325ULL;
    size_t total = 0;
    if (strcmp(argv[1], "fread") == 0) {
        unsigned char *all = malloc(size + 1);
        FILE *stream = fopen(argv[2], "r");
        if (all == NULL || stream == NULL) {
            perror(argv[2]);
            return 1;
        }
        /* One more than the file, so the end is found in the same call. */
        total = fread(all, 1, size + 1, stream);
        if (ferror(stream)) {
            perror(argv[2]);
            return 1;
        }
        hash = fnv(all, total, hash);
        fclose(stream);
        free(all);
    } else {
        unsigned char *piece = malloc(CALL);
        int fd = open(argv[2], O_RDONLY);
        if (piece == NULL || fd < 0) {
            perror(argv[2]);
            return 1;
        }
        for (;;) {
            ssize_t got = read(fd, piece, CALL);
            if (got < 0) {
                perror(argv[2]);
                return 1;
            }
            if (got == 0)
                break;
            hash = fnv(piece, (size_t)got, hash);
            total += (size_t)got;
        }
        close(fd);
        free(piece);
    }
    printf("cread %s: %zu bytes, fnv %016llx\n", argv[1], total, (unsigned long long)hash);
    return total == size ? 0 : 1;
}
