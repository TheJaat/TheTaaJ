/* temp.c - files with names nobody else has (stdlib.h, stdio.h; J86):
 * mkstemp, mkostemp, mkdtemp, tmpfile.
 *
 * The six X at the end of a template become letters and digits from the
 * kernel's random generator, and the file is made with O_CREAT|O_EXCL -
 * made only if new - so two programs, or two threads, never get the same
 * one: a name taken already is tried again with others, a hundred times. */

#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/random.h>
#include <sys/stat.h>
#include <unistd.h>

/* The template's last six characters, if they are all X; else NULL. */
static char *six_x(char *template)
{
    size_t length = strlen(template);
    if (length < 6 || memcmp(template + length - 6, "XXXXXX", 6) != 0) {
        errno = EINVAL;
        return NULL;
    }
    return template + length - 6;
}

static void fill(char *x)
{
    static const char letters[] = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    unsigned char bytes[6];
    if (getrandom(bytes, sizeof bytes, 0) != (ssize_t)sizeof bytes)
        memset(bytes, 0, sizeof bytes); /* cannot happen: the kernel's generator does not fail */
    for (int i = 0; i < 6; i++)
        x[i] = letters[bytes[i] % (sizeof letters - 1)];
}

int mkostemp(char *template, int flags)
{
    char *x = six_x(template);
    if (x == NULL)
        return -1;
    for (int tries = 0; tries < 100; tries++) {
        fill(x);
        int fd = open(template, O_RDWR | O_CREAT | O_EXCL | (flags & ~O_ACCMODE), 0600);
        if (fd >= 0 || errno != EEXIST)
            return fd;
    }
    memcpy(x, "XXXXXX", 6);
    errno = EEXIST;
    return -1;
}

int mkstemp(char *template)
{
    return mkostemp(template, 0);
}

char *mkdtemp(char *template)
{
    char *x = six_x(template);
    if (x == NULL)
        return NULL;
    for (int tries = 0; tries < 100; tries++) {
        fill(x);
        if (mkdir(template, 0700) == 0)
            return template;
        if (errno != EEXIST)
            return NULL;
    }
    memcpy(x, "XXXXXX", 6);
    errno = EEXIST;
    return NULL;
}

/* A file nobody can name: made, then removed at once - it lives on while
 * it is open (the file service keeps a removed file for whoever has it). */
FILE *tmpfile(void)
{
    char name[] = "/tmp/tmpfile.XXXXXX";
    int fd = mkostemp(name, 0);
    if (fd < 0)
        return NULL;
    unlink(name);
    FILE *file = fdopen(fd, "w+");
    if (file == NULL)
        close(fd);
    return file;
}

/* The old ways to a name (libc-conf-1): each only finds a name no file
 * has now, and another program can take it before the caller uses it -
 * mkstemp and tmpfile make the file at once, and are what to use. Weak,
 * so an old program's own mktemp does not clash with this file's
 * mkstemp. */

/* 1 if nothing is at `path` now (a dangling link is something), 0 if
 * something is; -1, errno set, if it cannot be told (EACCES, ENOTDIR:
 * another name in the same place will not do better). */
static int free_name(const char *path)
{
    struct stat status;
    if (lstat(path, &status) == 0)
        return 0;
    return errno == ENOENT ? 1 : -1;
}

__attribute__((__weak__)) char *mktemp(char *template)
{
    char *x = six_x(template);
    if (x == NULL) {
        if (template[0] != '\0')
            template[0] = '\0';
        return template;
    }
    for (int tries = 0; tries < 100; tries++) {
        fill(x);
        int answer = free_name(template);
        if (answer != 0) {
            if (answer < 0)
                template[0] = '\0';
            return template;
        }
    }
    template[0] = '\0';
    errno = EEXIST;
    return template;
}

/* tmpnam(s): a name in P_tmpdir no file has now, in s (L_tmpnam bytes)
 * or, with s NULL, in static storage the next call overwrites. */
__attribute__((__weak__)) char *tmpnam(char *s)
{
    static char own[L_tmpnam];
    char name[] = P_tmpdir "/tmpnam.XXXXXX";
    for (int tries = 0; tries < 100; tries++) {
        fill(name + sizeof name - 7);
        int answer = free_name(name);
        if (answer < 0)
            return NULL;
        if (answer > 0) {
            char *to = s != NULL ? s : own;
            memcpy(to, name, sizeof name);
            return to;
        }
    }
    errno = EEXIST;
    return NULL;
}

/* tempnam(dir, prefix): as tmpnam, in a string from malloc, in the
 * directory TMPDIR names - if it is one this program may write in -, or
 * else `dir` (the same), or else P_tmpdir; the name starts with up to
 * five bytes of `prefix` (NULL: "tmp"). */
__attribute__((__weak__)) char *tempnam(const char *dir, const char *prefix)
{
    const char *choices[] = {getenv("TMPDIR"), dir, P_tmpdir};
    const char *at = P_tmpdir;
    for (int i = 0; i < 3; i++) {
        struct stat status;
        if (choices[i] != NULL && choices[i][0] != '\0' && stat(choices[i], &status) == 0 &&
            S_ISDIR(status.st_mode) && access(choices[i], W_OK | X_OK) == 0) {
            at = choices[i];
            break;
        }
    }
    if (prefix == NULL)
        prefix = "tmp";
    size_t length = strlen(at), start = strnlen(prefix, 5);
    char *name = malloc(length + 1 + start + 7);
    if (name == NULL)
        return NULL;
    memcpy(name, at, length);
    name[length] = '/';
    memcpy(name + length + 1, prefix, start);
    memcpy(name + length + 1 + start, "XXXXXX", 7);
    for (int tries = 0; tries < 100; tries++) {
        fill(name + length + 1 + start);
        int answer = free_name(name);
        if (answer > 0)
            return name;
        if (answer < 0) {
            int reason = errno;
            free(name);
            errno = reason;
            return NULL;
        }
    }
    free(name);
    errno = EEXIST;
    return NULL;
}
