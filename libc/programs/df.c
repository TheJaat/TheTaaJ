/* df - how big each file system is and how much room is left (K227).
 *
 *   df [-h] [PATH...]
 *
 * For each PATH, the file system it is on: its size, what is used, what
 * a program may still have, the part used, and the path. Sizes are in
 * KiB (1024 bytes), or with -h in K, M or G, whichever reads best. With
 * no PATH: / and each of TheTaaJ's mount points (/mnt, /tmp, /system)
 * that is a file system of its own - one whose numbers are not /'s; a
 * program cannot read a table of mounts here, so that is how it knows.
 *
 * A file system that cannot say (/tmp's files in memory, /proc) is
 * left out of the list, and named with "cannot say" when asked for.
 * Exits 1 if a PATH could not be asked about at all.
 *
 * ST_RDONLY is not shown: df is given only channels that look, so to it
 * every volume is read-only, which says nothing about the volume.
 *
 * statvfs (sys/statvfs.h) is all it uses: the same file compiles on
 * the host. */

#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <sys/statvfs.h>
#include <unistd.h>

static int human;

/* `kib` as the column shows it. */
static void size(char *out, size_t room, unsigned long long kib)
{
    if (!human)
        snprintf(out, room, "%llu", kib);
    else if (kib < 1024)
        snprintf(out, room, "%lluK", kib);
    else if (kib < 1024 * 1024)
        snprintf(out, room, "%llu.%lluM", kib / 1024, kib % 1024 * 10 / 1024);
    else
        snprintf(out, room, "%llu.%lluG", kib / (1024 * 1024), kib / 1024 % 1024 * 10 / 1024);
}

static void row(const char *path, const struct statvfs *fs)
{
    unsigned long long unit = fs->f_frsize ? fs->f_frsize : fs->f_bsize;
    unsigned long long total = fs->f_blocks * unit / 1024;
    unsigned long long used = (fs->f_blocks - fs->f_bfree) * unit / 1024;
    unsigned long long avail = fs->f_bavail * unit / 1024;
    /* The part used of what a program could have, rounded up, as POSIX
     * says: used / (used + available). */
    unsigned long long part = used + avail ? (used * 100 + used + avail - 1) / (used + avail) : 0;
    char a[32], b[32], c[32];
    size(a, sizeof a, total);
    size(b, sizeof b, used);
    size(c, sizeof c, avail);
    printf("%10s %10s %10s %4llu%% %s\n", a, b, c, part, path);
}

static int same(const struct statvfs *a, const struct statvfs *b)
{
    return a->f_bsize == b->f_bsize && a->f_blocks == b->f_blocks && a->f_bfree == b->f_bfree && a->f_namemax == b->f_namemax;
}

int main(int argc, char **argv)
{
    int option;
    while ((option = getopt(argc, argv, "h")) != -1) {
        if (option != 'h') {
            fprintf(stderr, "usage: df [-h] [PATH...]\n");
            return 2;
        }
        human = 1;
    }
    printf("%10s %10s %10s %5s %s\n", human ? "Size" : "KiB", "Used", "Available", "Use%", "Path");
    struct statvfs fs, root;
    if (optind == argc) {
        if (statvfs("/", &root) != 0) {
            fprintf(stderr, "df: /: %s\n", strerror(errno));
            return 1;
        }
        row("/", &root);
        static const char *const mounts[] = {"/mnt", "/tmp", "/system"};
        for (size_t i = 0; i < sizeof mounts / sizeof *mounts; i++)
            if (statvfs(mounts[i], &fs) == 0 && !same(&fs, &root))
                row(mounts[i], &fs);
        return 0;
    }
    int failed = 0;
    for (int i = optind; i < argc; i++) {
        if (statvfs(argv[i], &fs) == 0)
            row(argv[i], &fs);
        else if (errno == ENOSYS)
            printf("%10s %10s %10s %5s %s (cannot say)\n", "-", "-", "-", "-", argv[i]);
        else {
            fprintf(stderr, "df: %s: %s\n", argv[i], strerror(errno));
            failed = 1;
        }
    }
    return failed;
}
