/* mmappaged: mmap of a big file through the file service's paged
 * objects (J79 with J29 part 2). FILE is copied to mapped.big - a file
 * past one MAP (4 MiB), so the service answers mmap with a paged object,
 * each page read from the file when first touched - and mapped twice:
 * read-only, and private and writable. Pages far apart are compared with
 * what pread reads; a write to the private mapping is that mapping's
 * alone - not in the file, not in the read-only one. Then the file is
 * written over while it is mapped: the mappings keep the bytes they had
 * (the service holds the old version), and a new mapping has the new.
 *
 *   mmappaged FILE
 */
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

static int copy(const char *from, const char *to, off_t *size)
{
    int in = open(from, O_RDONLY), out = open(to, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (in < 0 || out < 0)
        return -1;
    static char buffer[1 << 16];
    ssize_t n;
    *size = 0;
    while ((n = read(in, buffer, sizeof buffer)) > 0) {
        if (write(out, buffer, (size_t)n) != n)
            return -1;
        *size += n;
    }
    close(in);
    return close(out) == 0 && n == 0 ? 0 : -1;
}

int main(int argc, char **argv)
{
    if (argc != 2) {
        fprintf(stderr, "usage: mmappaged FILE\n");
        return 2;
    }
    const char *name = "mapped.big";
    off_t size;
    if (copy(argv[1], name, &size) != 0 || size <= (4 << 20)) {
        printf("mmappaged: %s not copied, or not past 4 MiB\n", argv[1]);
        return 1;
    }
    int fd = open(name, O_RDWR);
    char *shared = mmap(NULL, (size_t)size, PROT_READ, MAP_PRIVATE, fd, 0);
    char *own = mmap(NULL, (size_t)size, PROT_READ | PROT_WRITE, MAP_PRIVATE, fd, 0);
    if (fd < 0 || shared == MAP_FAILED || own == MAP_FAILED) {
        printf("mmappaged: %s not mapped\n", name);
        return 1;
    }
    long page = sysconf(_SC_PAGESIZE);
    long pages = (long)((size + page - 1) / page), compared = 0, wrong = 0;
    char *bytes = malloc((size_t)page);
    for (long n = 0; n < pages; n += 53) {
        ssize_t got = pread(fd, bytes, (size_t)page, (off_t)n * page);
        if (got <= 0 || memcmp(bytes, shared + n * page, (size_t)got) != 0 || memcmp(bytes, own + n * page, (size_t)got) != 0)
            wrong++;
        compared++;
    }
    /* A private write: that mapping's alone. */
    unsigned char before = (unsigned char)shared[page + 7];
    own[page + 7] = (char)(before ^ 0xff);
    unsigned char in_file;
    if (pread(fd, &in_file, 1, page + 7) != 1 || in_file != before || (unsigned char)shared[page + 7] != before
        || (unsigned char)own[page + 7] != (before ^ 0xff))
        wrong++;
    /* The file written over while mapped: the mappings keep the old
     * bytes (the last page never touched yet among them), a new mapping
     * has the new. */
    long last = pages - 1;
    unsigned char old_last;
    if (pread(fd, &old_last, 1, (off_t)last * page) != 1)
        wrong++;
    unsigned char changed = (unsigned char)(old_last ^ 0x5a);
    if (pwrite(fd, &changed, 1, (off_t)last * page) != 1) {
        printf("mmappaged: %s not written while mapped\n", name);
        return 1;
    }
    if ((unsigned char)shared[last * page] != old_last)
        wrong++;
    char *again = mmap(NULL, (size_t)size, PROT_READ, MAP_PRIVATE, fd, 0);
    if (again == MAP_FAILED || (unsigned char)again[last * page] != changed)
        wrong++;
    munmap(again, (size_t)size);
    munmap(own, (size_t)size);
    munmap(shared, (size_t)size);
    close(fd);
    unlink(name);
    printf("mmappaged: %ld of %ld pages compared, a private write kept to its mapping, the file written while mapped: %ld wrong\n",
           compared, pages, wrong);
    return wrong != 0;
}
