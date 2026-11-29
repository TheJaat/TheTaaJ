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
