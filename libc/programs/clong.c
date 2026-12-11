/* clong - names of 255 bytes and paths of 4095, through the C library
   (TheTaaJ J118, names255-2): made, listed, opened, renamed and removed;
   one byte more refused with ENAMETOOLONG; the limits as limits.h and
   pathconf say them. It leaves three files for the boot test: K... and
   L... for the shell to remove and rename, and P... for the host to read
   with tfstool - each name 255 bytes of its letter. */

#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

_Static_assert(NAME_MAX == 255, "limits.h's NAME_MAX is the file protocol's");
_Static_assert(PATH_MAX == 4096, "limits.h's PATH_MAX is the file protocol's room for a path");

static int checks, failed;

#define CHECK(ok, what)                                                   \
    do {                                                                  \
        checks++;                                                         \
        if (!(ok)) {                                                      \
            failed++;                                                     \
            printf("clong: FAILED: %s (errno %d)\n", what, errno);        \
        }                                                                 \
    } while (0)

/* `length` bytes of `letter`, and a zero. */
static void name_of(char *out, char letter, size_t length)
{
    memset(out, letter, length);
    out[length] = 0;
}

static int put(const char *path, const char *text)
{
    int fd = open(path, O_CREAT | O_WRONLY | O_TRUNC, 0644);
    if (fd < 0)
        return -1;
    ssize_t n = write(fd, text, strlen(text));
    return close(fd) == 0 && n == (ssize_t)strlen(text) ? 0 : -1;
}

static int holds(const char *path, const char *text)
{
    char got[64];
    int fd = open(path, O_RDONLY);
    if (fd < 0)
        return 0;
    ssize_t n = read(fd, got, sizeof got);
    close(fd);
    return n == (ssize_t)strlen(text) && memcmp(got, text, (size_t)n) == 0;
}

static int listed(const char *name)
{
    DIR *dir = opendir(".");
    int found = 0;
    if (!dir)
        return 0;
    for (struct dirent *entry; (entry = readdir(dir));)
        found |= strcmp(entry->d_name, name) == 0;
    closedir(dir);
    return found;
}

int main(void)
{
    static char a[NAME_MAX + 2], b[NAME_MAX + 2], over[NAME_MAX + 2], path[PATH_MAX + 2];

    CHECK(pathconf(".", _PC_NAME_MAX) == NAME_MAX, "pathconf says NAME_MAX");
    CHECK(pathconf(".", _PC_PATH_MAX) == PATH_MAX, "pathconf says PATH_MAX");

    /* Names of 64, 65, 200 and 255 bytes: made, listed, renamed, read
       through the new name, removed. */
    static const size_t lengths[] = {64, 65, 200, 255};
    for (size_t i = 0; i < sizeof lengths / sizeof lengths[0]; i++) {
        name_of(a, 'a', lengths[i]);
        name_of(b, 'b', lengths[i]);
        CHECK(put(a, "a long name\n") == 0, "a long name made");
        CHECK(listed(a), "a long name listed");
        CHECK(rename(a, b) == 0, "a long name renamed");
        CHECK(!listed(a) && access(a, F_OK) != 0 && errno == ENOENT, "the old name gone");
        CHECK(holds(b, "a long name\n"), "read through the new name");
        CHECK(unlink(b) == 0 && !listed(b), "a long name removed");
    }

    /* 256 bytes: refused, before anything reaches the file service. */
    name_of(over, 'o', NAME_MAX + 1);
    errno = 0;
    CHECK(open(over, O_CREAT | O_WRONLY, 0644) < 0 && errno == ENAMETOOLONG, "256 bytes refused");
    name_of(a, 'a', NAME_MAX);
    CHECK(put(a, "x") == 0, "made to rename");
    errno = 0;
    CHECK(rename(a, over) != 0 && errno == ENAMETOOLONG && listed(a), "a rename to 256 bytes refused");
    CHECK(unlink(a) == 0, "removed");

    /* A path of PATH_MAX - 1 bytes: 15 directories of 255 and a name of
       255. One byte more is refused. */
    size_t at = 0;
    for (int depth = 0; depth < 15; depth++) {
        if (depth)
            path[at++] = '/';
        name_of(path + at, (char)('c' + depth), NAME_MAX);
        at += NAME_MAX;
        CHECK(mkdir(path, 0755) == 0, "a directory of 255 bytes made");
    }
    size_t dirs = at;
    path[at++] = '/';
    name_of(path + at, 'z', NAME_MAX);
    CHECK(strlen(path) == PATH_MAX - 1, "the path is PATH_MAX - 1 bytes");
    CHECK(put(path, "deep\n") == 0 && holds(path, "deep\n"), "a file at the deepest path");
    CHECK(unlink(path) == 0, "the deepest file removed");
    path[dirs] = 0;
    strcat(path, "/y/");
    name_of(path + strlen(path), 'z', PATH_MAX - strlen(path));
    errno = 0;
    CHECK(strlen(path) == PATH_MAX && open(path, O_CREAT | O_WRONLY, 0644) < 0 && errno == ENAMETOOLONG, "a path of PATH_MAX refused");
    for (int depth = 14; depth >= 0; depth--) {
        path[depth * (NAME_MAX + 1) + NAME_MAX] = 0;
        CHECK(rmdir(path) == 0, "a directory of 255 bytes removed");
    }

    /* What the boot test goes on with. */
    name_of(a, 'K', NAME_MAX);
    CHECK(put(a, "for the shell to remove\n") == 0, "K made");
    name_of(a, 'L', NAME_MAX);
    CHECK(put(a, "for the shell to rename\n") == 0, "L made");
    name_of(a, 'P', NAME_MAX);
    CHECK(put(a, "kept for the host\n") == 0, "P made");

    printf("clong: %d checks, %s\n", checks, failed ? "some failed" : "all passed");
    return failed != 0;
}
