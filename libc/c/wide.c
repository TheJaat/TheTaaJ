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
#include <stdarg.h>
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

/* Wide strings in order (J40): in the C locale, TheTaaJ's only one, the
 * order of their characters' numbers - wcscmp's. wcsxfrm's form of a
 * string is then the string itself. */
int wcscoll(const wchar_t *a, const wchar_t *b)
{
    return wcscmp(a, b);
}

size_t wcsxfrm(wchar_t *to, const wchar_t *from, size_t size)
{
    size_t length = wcslen(from);
    if (length < size)
        wmemcpy(to, from, length + 1);
    return length;
}

/* The wide printf family (J40): the format made UTF-8, printed by the
 * narrow printf (which knows %lc and %ls), and the text made wide again.
 * A width or precision counts bytes, as the narrow printf's do: the same
 * as characters for ASCII text. */
static char *narrow_format(const wchar_t *format)
{
    mbstate_t state = {0};
    const wchar_t *from = format;
    size_t length = wcsrtombs(NULL, &from, 0, &state);
    if (length == (size_t)-1)
        return NULL;
    char *text = malloc(length + 1);
    if (text == NULL)
        return NULL;
    from = format;
    memset(&state, 0, sizeof state);
    wcsrtombs(text, &from, length + 1, &state);
    return text;
}

/* Printed narrow, into a new block; its length, or -1. */
static int print_narrow(char **text, const wchar_t *format, va_list arguments)
{
    char *narrow = narrow_format(format);
    if (narrow == NULL)
        return -1;
    int length = vasprintf(text, narrow, arguments);
    free(narrow);
    return length;
}

int vswprintf(wchar_t *to, size_t size, const wchar_t *format, va_list arguments)
{
    char *text;
    if (print_narrow(&text, format, arguments) < 0)
        return -1;
    mbstate_t state = {0};
    const char *from = text;
    size_t count = mbsrtowcs(NULL, &from, 0, &state);
    if (count == (size_t)-1) {
        free(text);
        return -1;
    }
    if (size == 0) {
        free(text);
        errno = EOVERFLOW;
        return -1;
    }
    /* As much as fits, ended; and -1 if that was not all of it (unlike
     * snprintf, swprintf says no count for what did not fit). */
    from = text;
    memset(&state, 0, sizeof state);
    size_t made = mbsrtowcs(to, &from, size - 1, &state);
    to[made == (size_t)-1 ? 0 : made] = 0;
    free(text);
    if (count >= size) {
        errno = EOVERFLOW;
        return -1;
    }
    return (int)count;
}

int swprintf(wchar_t *to, size_t size, const wchar_t *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    int count = vswprintf(to, size, format, arguments);
    va_end(arguments);
    return count;
}

int vfwprintf(FILE *stream, const wchar_t *format, va_list arguments)
{
    char *text;
    int length = print_narrow(&text, format, arguments);
    if (length < 0)
        return -1;
    /* What was printed, in characters. */
    size_t count = mbstowcs(NULL, text, 0);
    int failed = fwrite(text, 1, (size_t)length, stream) != (size_t)length;
    free(text);
    return failed || count == (size_t)-1 ? -1 : (int)count;
}

int fwprintf(FILE *stream, const wchar_t *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    int count = vfwprintf(stream, format, arguments);
    va_end(arguments);
    return count;
}

int vwprintf(const wchar_t *format, va_list arguments)
{
    return vfwprintf(stdout, format, arguments);
}

int wprintf(const wchar_t *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    int count = vfwprintf(stdout, format, arguments);
    va_end(arguments);
    return count;
}
