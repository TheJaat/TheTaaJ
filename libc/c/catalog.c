/* catalog.c - message catalogs (nl_types.h): catopen, catgets,
 * catclose, for catalogs in musl's binary format. musl's catopen.c
 * (MIT, release 1.2.5: libc/c/musl/COPYRIGHT) is where NLSPATH's
 * expansion below comes from; the reading is TheTaaJ's own: the file is
 * read into memory (not mapped), and every offset in it is checked
 * before it is used - musl trusts a catalog's offsets, so a damaged one
 * is read past its end.
 *
 * The format, every number 32 bits big-endian: a 20-byte header (the
 * magic 0xff88ff89, the number of sets, the bytes after the header, the
 * messages' offset, the strings' offset - both from the header's end),
 * then the sets (12 bytes each: its number, how many messages, the
 * first's index), sorted by number; the messages (12 bytes each: its
 * number, unused, its string's offset from the strings' start), each
 * set's sorted by number; and the strings, each ending in a 0. */

#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <locale.h>
#include <nl_types.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#define CATALOG_MAGIC 0xff88ff89u
/* What this library's catalogs carry, so catgets can tell one. */
#define OPEN_MAGIC 0x43415447u /* "CATG" */

struct catalog {
    uint32_t magic; /* OPEN_MAGIC while open */
    size_t size;    /* the file's bytes */
    unsigned char bytes[];
};

static uint32_t number(const unsigned char *at)
{
    return (uint32_t)at[0] << 24 | (uint32_t)at[1] << 16 | (uint32_t)at[2] << 8 | at[3];
}

/* The file at `path` read whole and checked, or NULL. */
static struct catalog *read_catalog(const char *path)
{
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0)
        return NULL;
    struct stat status;
    struct catalog *catalog = NULL;
    if (fstat(fd, &status) != 0 || !S_ISREG(status.st_mode) || status.st_size < 20 ||
        (unsigned long long)status.st_size > SIZE_MAX - sizeof *catalog)
        goto out;
    size_t size = (size_t)status.st_size;
    catalog = malloc(sizeof *catalog + size);
    if (catalog == NULL)
        goto out;
    size_t got = 0;
    while (got < size) {
        ssize_t n = read(fd, catalog->bytes + got, size - got);
        if (n < 0 && errno == EINTR)
            continue;
        if (n <= 0)
            break;
        got += (size_t)n;
    }
    const unsigned char *b = catalog->bytes;
    /* Its header says its size, and its tables lie inside it. */
    if (got != size || number(b) != CATALOG_MAGIC || 20 + (unsigned long long)number(b + 8) != size ||
        20 + 12ULL * number(b + 4) > size || 20 + (unsigned long long)number(b + 12) > size ||
        20 + (unsigned long long)number(b + 16) > size) {
        free(catalog);
        catalog = NULL;
        goto out;
    }
    catalog->magic = OPEN_MAGIC;
    catalog->size = size;
out:
    close(fd);
    return catalog;
}

nl_catd catopen(const char *name, int flag)
{
    struct catalog *catalog;
    if (name == NULL || name[0] == '\0') {
        errno = ENOENT;
        return (nl_catd)-1;
    }
    if (strchr(name, '/')) {
        catalog = read_catalog(name);
        if (catalog == NULL) {
            errno = ENOENT;
            return (nl_catd)-1;
        }
        return catalog;
    }
    const char *path = getenv("NLSPATH");
    if (path == NULL) {
        errno = ENOENT;
        return (nl_catd)-1;
    }
    const char *lang = flag == NL_CAT_LOCALE ? setlocale(LC_MESSAGES, NULL) : getenv("LANG");
    if (lang == NULL)
        lang = "";
    char buffer[PATH_MAX];
    /* NLSPATH's templates, ':' between them (musl's loop). */
    for (const char *p = path, *end; *p; p = end) {
        size_t i = 0;
        end = strchr(p, ':');
        if (end == NULL)
            end = p + strlen(p);
        for (; p < end; p++) {
            const char *v;
            size_t l;
            if (*p != '%') {
                v = p;
                l = 1;
            } else {
                switch (*++p) {
                case 'N': v = name; l = strlen(v); break;
                case 'L': v = lang; l = strlen(v); break;
                case 'l': v = lang; l = strcspn(v, "_.@"); break;
                case 't':
                    v = strchr(lang, '_');
                    v = v ? v + 1 : lang + strlen(lang);
                    l = strcspn(v, ".@");
                    break;
                case 'c': v = "UTF-8"; l = 5; break;
                case '%': v = "%"; l = 1; break;
                default: v = NULL; l = 0;
                }
            }
            if (v == NULL || l >= sizeof buffer - i)
                break;
            memcpy(buffer + i, v, l);
            i += l;
        }
        if (!*end && (p < end || !i))
            break;
        if (p < end) {
            /* A template too long or with an unknown %: the next. */
            p = end;
            if (*end)
                end++;
            continue;
        }
        if (*end)
            end++;
        buffer[i] = '\0';
        /* An empty template (a leading ':' or '::') is the name itself. */
        catalog = read_catalog(i ? buffer : name);
        if (catalog != NULL)
            return catalog;
    }
    errno = ENOENT;
    return (nl_catd)-1;
}

/* The 12-byte record numbered `wanted` among `count` sorted ones at
 * `table`, or NULL. */
static const unsigned char *find(const unsigned char *table, uint32_t count, uint32_t wanted)
{
    uint32_t low = 0, high = count;
    while (low < high) {
        uint32_t middle = low + (high - low) / 2;
        uint32_t at = number(table + 12 * (size_t)middle);
        if (at == wanted)
            return table + 12 * (size_t)middle;
        if (at < wanted)
            low = middle + 1;
        else
            high = middle;
    }
    return NULL;
}

static struct catalog *open_catalog(nl_catd catd)
{
    struct catalog *catalog = catd;
    if (catd == (nl_catd)-1 || catd == NULL || catalog->magic != OPEN_MAGIC)
        return NULL;
    return catalog;
}

char *catgets(nl_catd catd, int set, int message, const char *s)
{
    struct catalog *catalog = open_catalog(catd);
    if (catalog == NULL) {
        errno = EBADF;
        return (char *)s;
    }
    const unsigned char *b = catalog->bytes;
    size_t size = catalog->size;
    const unsigned char *sets = b + 20;
    const unsigned char *entry = find(sets, number(b + 4), (uint32_t)set);
    if (entry == NULL) {
        errno = ENOMSG;
        return (char *)s;
    }
    size_t messages = 20 + (size_t)number(b + 12);
    unsigned long long first = number(entry + 8), count = number(entry + 4);
    if (messages + 12 * (first + count) > size) {
        /* A set whose messages are not inside the file: none. */
        errno = ENOMSG;
        return (char *)s;
    }
    entry = find(b + messages + 12 * first, (uint32_t)count, (uint32_t)message);
    if (entry == NULL) {
        errno = ENOMSG;
        return (char *)s;
    }
    unsigned long long at = 20 + (unsigned long long)number(b + 16) + number(entry + 8);
    if (at >= size || memchr(b + at, 0, size - at) == NULL) {
        errno = ENOMSG;
        return (char *)s;
    }
    return (char *)(b + at);
}

int catclose(nl_catd catd)
{
    struct catalog *catalog = open_catalog(catd);
    if (catalog == NULL) {
        errno = EBADF;
        return -1;
    }
    catalog->magic = 0;
    free(catalog);
    return 0;
}
