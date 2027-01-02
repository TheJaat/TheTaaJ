/* posix.c - small POSIX and BSD functions that had no home
 * (libc-conf-1): string copies (memccpy, stpncpy, strlcpy, strlcat,
 * wcpcpy, wcpncpy), ffs, the radix-64 numbers a64l and l64a, getsubopt,
 * dprintf, the reentrant asctime_r and ctime_r, clock_settime and
 * clock_getcpuclockid, wcsftime, readdir_r, and the read-write lock's
 * and barrier's attributes. Each as POSIX (or, for strlcpy and strlcat,
 * POSIX 2024 and the BSDs) says; the headers say what they do.
 *
 * Each is weak: many programs written before C libraries had these
 * bring their own (sc's strlcpy and strlcat, nasm's strlcpy), and a
 * program's own must win, not clash with this file's when the linker
 * takes this file for another of its functions. */

#include <dirent.h>
#include <errno.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <time.h>
#include <unistd.h>
#include <wchar.h>

#define WEAK __attribute__((__weak__))

WEAK void *memccpy(void *to, const void *from, int c, size_t n)
{
    unsigned char *d = to;
    const unsigned char *s = from;
    for (size_t i = 0; i < n; i++) {
        d[i] = s[i];
        if (s[i] == (unsigned char)c)
            return d + i + 1;
    }
    return NULL;
}

WEAK char *stpncpy(char *to, const char *from, size_t n)
{
    size_t length = strnlen(from, n);
    memcpy(to, from, length);
    memset(to + length, 0, n - length);
    return to + length;
}

WEAK size_t strlcpy(char *to, const char *from, size_t size)
{
    size_t length = strlen(from);
    if (size > 0) {
        size_t n = length < size - 1 ? length : size - 1;
        memcpy(to, from, n);
        to[n] = '\0';
    }
    return length;
}

WEAK size_t strlcat(char *to, const char *from, size_t size)
{
    size_t have = strnlen(to, size);
    if (have == size)
        return size + strlen(from); /* no terminator in `size`: nothing added */
    return have + strlcpy(to + have, from, size - have);
}

WEAK wchar_t *wcpcpy(wchar_t *to, const wchar_t *from)
{
    while ((*to = *from++) != L'\0')
        to++;
    return to;
}

WEAK wchar_t *wcpncpy(wchar_t *to, const wchar_t *from, size_t n)
{
    size_t length = wcsnlen(from, n);
    wmemcpy(to, from, length);
    wmemset(to + length, L'\0', n - length);
    return to + length;
}

WEAK int ffs(int value)
{
    return __builtin_ffs(value);
}

WEAK int ffsl(long value)
{
    return __builtin_ffsl(value);
}

WEAK int ffsll(long long value)
{
    return __builtin_ffsll(value);
}

/* The radix-64 digits of a64l and l64a: '.' 0, '/' 1, '0'-'9' 2-11,
 * 'A'-'Z' 12-37, 'a'-'z' 38-63. */
static const char digits64[] = "./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/* a64l(text): up to six digits, the least significant first, read as a
 * 32-bit number (POSIX: a long's low 32 bits, sign-extended); stops at
 * the first character that is no digit. */
WEAK long a64l(const char *text)
{
    uint32_t value = 0;
    for (int i = 0; i < 6 && text[i] != '\0'; i++) {
        const char *at = strchr(digits64, text[i]);
        if (at == NULL)
            break;
        value |= (uint32_t)(at - digits64) << (6 * i);
    }
    return (long)(int32_t)value;
}

/* l64a(value): the low 32 bits of `value` as a64l reads them, in a
 * buffer the next call overwrites; "" for 0. */
WEAK char *l64a(long value)
{
    static char text[7];
    uint32_t v = (uint32_t)value;
    int i = 0;
    for (; v != 0 && i < 6; i++, v >>= 6)
        text[i] = digits64[v & 63];
    text[i] = '\0';
    return text;
}

/* getsubopt(&options, keys, &value): the first suboption in `options`
 * (up to a ',', which becomes a 0; *options is moved past it) looked for
 * among `keys`: its index, with *value its text after '=' or NULL; -1
 * for one not in keys, *value then the whole suboption (as glibc and
 * the BSDs give it). */
WEAK int getsubopt(char **options, char *const *keys, char **value)
{
    char *s = *options;
    char *comma = strchr(s, ',');
    if (comma != NULL) {
        *comma = '\0';
        *options = comma + 1;
    } else {
        *options = s + strlen(s);
    }
    *value = NULL;
    for (int i = 0; keys[i] != NULL; i++) {
        size_t length = strlen(keys[i]);
        if (strncmp(keys[i], s, length) != 0)
            continue;
        if (s[length] == '=') {
            *value = s + length + 1;
            return i;
        }
        if (s[length] == '\0')
            return i;
    }
    *value = s;
    return -1;
}

/* dprintf(fd, format, ...): printf to a descriptor, written whole (a
 * short write is written on); the bytes written, or -1 with errno. */
WEAK int vdprintf(int fd, const char *format, va_list arguments)
{
    char small[512];
    va_list again;
    va_copy(again, arguments);
    int length = vsnprintf(small, sizeof small, format, arguments);
    char *text = small;
    if (length >= 0 && (size_t)length >= sizeof small) {
        text = malloc((size_t)length + 1);
        if (text == NULL) {
            va_end(again);
            errno = ENOMEM;
            return -1;
        }
        vsnprintf(text, (size_t)length + 1, format, again);
    }
    va_end(again);
    if (length < 0)
        return -1;
    size_t done = 0;
    while (done < (size_t)length) {
        ssize_t n = write(fd, text + done, (size_t)length - done);
        if (n < 0) {
            if (errno == EINTR)
                continue;
            break;
        }
        done += (size_t)n;
    }
    if (text != small) {
        int saved = errno;
        free(text);
        errno = saved;
    }
    return done == (size_t)length ? length : -1;
}

WEAK int dprintf(int fd, const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    int n = vdprintf(fd, format, arguments);
    va_end(arguments);
    return n;
}

/* asctime_r(t, text): asctime's "Sun Sep 16 01:03:52 1973\n" in `text`
 * (at least 26 bytes, as POSIX says); NULL with EOVERFLOW if it does
 * not fit (a year past 9999). */
WEAK char *asctime_r(const struct tm *t, char *text)
{
    if (strftime(text, 26, "%c\n", t) == 0) {
        errno = EOVERFLOW;
        return NULL;
    }
    return text;
}

WEAK char *ctime_r(const time_t *when, char *text)
{
    struct tm t;
    if (localtime_r(when, &t) == NULL)
        return NULL;
    return asctime_r(&t, text);
}

/* clock_settime: the time of day is set only with the system handle
 * (K156), which a program is not given (time.h). */
WEAK int clock_settime(clockid_t clock, const struct timespec *t)
{
    if (clock != CLOCK_REALTIME || t == NULL || t->tv_nsec < 0 || t->tv_nsec >= 1000000000L) {
        errno = EINVAL;
        return -1;
    }
    errno = EPERM;
    return -1;
}

WEAK int clock_getcpuclockid(pid_t pid, clockid_t *clock)
{
    if (pid != 0 && pid != getpid())
        return EPERM;
    *clock = CLOCK_PROCESS_CPUTIME_ID;
    return 0;
}

/* wcsftime: through strftime, in bytes - at most four a character
 * (UTF-8's longest), so the buffer may grow to 4 * size bytes. strftime
 * is given the format after one byte of its own ('x'), so that its
 * answer is never empty and a 0 can only mean "too small". */
WEAK size_t wcsftime(wchar_t *restrict to, size_t size, const wchar_t *restrict format, const struct tm *restrict t)
{
    if (size == 0)
        return 0;
    to[0] = L'\0';
    size_t format_bytes = wcstombs(NULL, format, 0);
    if (format_bytes == (size_t)-1 || format_bytes > SIZE_MAX - 2)
        return 0;
    char *narrow = malloc(format_bytes + 2);
    if (narrow == NULL)
        return 0;
    narrow[0] = 'x';
    wcstombs(narrow + 1, format, format_bytes + 1);
    size_t most = size <= (SIZE_MAX - 2) / 4 ? size * 4 + 2 : SIZE_MAX;
    size_t room = most < 256 ? most : 256;
    size_t written = 0;
    char *text = NULL;
    for (;;) {
        char *grown = realloc(text, room);
        if (grown == NULL)
            break;
        text = grown;
        written = strftime(text, room, narrow, t);
        if (written != 0 || room == most)
            break;
        room = room <= most / 2 ? room * 2 : most;
    }
    free(narrow);
    size_t count = 0;
    if (written != 0) {
        count = mbstowcs(to, text + 1, size);
        if (count == (size_t)-1 || count >= size) {
            count = 0;
            to[0] = L'\0';
        }
    }
    free(text);
    return count;
}

/* readdir_r: readdir's entry, copied. readdir's entry is its DIR's own,
 * so two threads reading two directories never share one. */
WEAK int readdir_r(DIR *restrict dir, struct dirent *restrict entry, struct dirent **restrict result)
{
    int saved = errno;
    errno = 0;
    struct dirent *next = readdir(dir);
    int reason = errno;
    errno = saved;
    if (next == NULL) {
        *result = NULL;
        return reason;
    }
    memcpy(entry, next, sizeof *entry);
    *result = entry;
    return 0;
}

/* A read-write lock's and a barrier's attributes: private only (their
 * waits are this program's own futexes, threads.rs and semaphores.rs),
 * so there is nothing to keep - PTHREAD_PROCESS_SHARED is EINVAL. */
WEAK int pthread_rwlockattr_init(pthread_rwlockattr_t *attr)
{
    attr->unused = 0;
    return 0;
}

WEAK int pthread_rwlockattr_destroy(pthread_rwlockattr_t *attr)
{
    (void)attr;
    return 0;
}

WEAK int pthread_rwlockattr_setpshared(pthread_rwlockattr_t *attr, int shared)
{
    (void)attr;
    return shared == PTHREAD_PROCESS_PRIVATE ? 0 : EINVAL;
}

WEAK int pthread_rwlockattr_getpshared(const pthread_rwlockattr_t *restrict attr, int *restrict shared)
{
    (void)attr;
    *shared = PTHREAD_PROCESS_PRIVATE;
    return 0;
}

WEAK int pthread_barrierattr_setpshared(pthread_barrierattr_t *attr, int shared)
{
    (void)attr;
    return shared == PTHREAD_PROCESS_PRIVATE ? 0 : EINVAL;
}

WEAK int pthread_barrierattr_getpshared(const pthread_barrierattr_t *restrict attr, int *restrict shared)
{
    (void)attr;
    *shared = PTHREAD_PROCESS_PRIVATE;
    return 0;
}
