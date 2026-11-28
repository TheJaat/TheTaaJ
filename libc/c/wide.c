/* wide.c - numbers from wide text, and wide characters in and out of a
 * stream (wchar.h; J11). musl's own versions of these sit on its stdio's
 * insides; these sit on TheTaaJ's stdio, through its public functions.
 *
 * Numbers: every character strtol and strtod accept is ASCII, so the
 * wide text's leading ASCII is copied to a narrow buffer, read by the
 * narrow function, and the end it gives mapped back - one narrow byte per
 * wide character, so the count is the same.
 *
 * Streams: the bytes are UTF-8; a character is read a byte at a time
 * with mbrtowc until it is whole, and written with wcrtomb. */

#include <errno.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

/* The leading characters a number could be made of, as narrow text:
 * all of them up to the first that is not ASCII, at most size - 1. */
static size_t narrow(const wchar_t *text, char *out, size_t size)
{
    size_t n = 0;
    while (n + 1 < size && text[n] != 0 && (unsigned long)text[n] < 0x80) {
        out[n] = (char)text[n];
        n++;
    }
    out[n] = 0;
    return n;
}

/* Long enough for any number written sensibly, and for the strange ones
 * libc-test writes (thousands of digits are truncated: their value has
 * long since overflowed, or underflowed, and says so). */
#define ROOM 4096

#define WIDE_TO(name, type, narrow_function)                              \
    type name(const wchar_t *text, wchar_t **end, int base)              \
    {                                                                     \
        char buffer[ROOM];                                                \
        narrow(text, buffer, sizeof buffer);                              \
        char *stop;                                                       \
        type value = narrow_function(buffer, &stop, base);                \
        if (end)                                                          \
            *end = (wchar_t *)text + (stop - buffer);                     \
        return value;                                                     \
    }

WIDE_TO(wcstol, long, strtol)
WIDE_TO(wcstoul, unsigned long, strtoul)
WIDE_TO(wcstoll, long long, strtoll)
WIDE_TO(wcstoull, unsigned long long, strtoull)

#define WIDE_FLOAT(name, type, narrow_function)                           \
    type name(const wchar_t *text, wchar_t **end)                         \
    {                                                                     \
        char buffer[ROOM];                                                \
        narrow(text, buffer, sizeof buffer);                              \
        char *stop;                                                       \
        type value = narrow_function(buffer, &stop);                      \
        if (end)                                                          \
            *end = (wchar_t *)text + (stop - buffer);                     \
        return value;                                                     \
    }

WIDE_FLOAT(wcstod, double, strtod)
WIDE_FLOAT(wcstof, float, strtof)
WIDE_FLOAT(wcstold, long double, strtold)

/* ---- streams ---- */

wint_t fgetwc(FILE *stream)
{
    mbstate_t state;
    memset(&state, 0, sizeof state);
    for (;;) {
        int byte = getc(stream);
        if (byte == EOF)
            return WEOF;
        char c = (char)byte;
        wchar_t wide;
        size_t used = mbrtowc(&wide, &c, 1, &state);
        if (used == (size_t)-2)
            continue; /* the character goes on in the next byte */
        if (used == (size_t)-1) {
            errno = EILSEQ; /* not UTF-8 */
            return WEOF;
        }
        return (wint_t)wide;
    }
}

wint_t getwc(FILE *stream)
{
    return fgetwc(stream);
}

wint_t getwchar(void)
{
    return fgetwc(stdin);
}

wint_t fputwc(wchar_t c, FILE *stream)
{
    char bytes[MB_LEN_MAX];
    mbstate_t state;
    memset(&state, 0, sizeof state);
    size_t length = wcrtomb(bytes, c, &state);
    if (length == (size_t)-1)
        return WEOF; /* errno EILSEQ, from wcrtomb */
    if (fwrite(bytes, 1, length, stream) != length)
        return WEOF;
    return (wint_t)c;
}

wint_t putwc(wchar_t c, FILE *stream)
{
    return fputwc(c, stream);
}

wint_t putwchar(wchar_t c)
{
    return fputwc(c, stdout);
}

/* One character back: its bytes, pushed back last first. A stream takes
 * back as many bytes as its ungetc does (stdio.c: one is all C
 * promises); a character of several may not fit, and that is WEOF. */
wint_t ungetwc(wint_t c, FILE *stream)
{
    if (c == WEOF)
        return WEOF;
    char bytes[MB_LEN_MAX];
    mbstate_t state;
    memset(&state, 0, sizeof state);
    size_t length = wcrtomb(bytes, (wchar_t)c, &state);
    if (length == (size_t)-1)
        return WEOF;
    for (size_t i = length; i > 0; i--)
        if (ungetc((unsigned char)bytes[i - 1], stream) == EOF)
            return WEOF;
    return c;
}

wchar_t *fgetws(wchar_t *to, int size, FILE *stream)
{
    if (size <= 0)
        return NULL;
    int n = 0;
    while (n < size - 1) {
        wint_t c = fgetwc(stream);
        if (c == WEOF) {
            if (n == 0)
                return NULL;
            break;
        }
        to[n++] = (wchar_t)c;
        if (c == L'\n')
            break;
    }
    to[n] = 0;
    return to;
}

int fputws(const wchar_t *s, FILE *stream)
{
    for (; *s; s++)
        if (fputwc(*s, stream) == WEOF)
            return -1;
    return 0;
}

/* A stream's orientation: TheTaaJ's streams take bytes and wide
 * characters alike, so each is whatever it is asked to be. */
int fwide(FILE *stream, int mode)
{
    (void)stream;
    return mode;
}
