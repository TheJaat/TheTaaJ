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
#include <stddef.h>
#include <stdint.h>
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
 * promises, more where the buffer has room already read); a character
 * of several may not fit, and that is WEOF - with the bytes already
 * pushed read off again, so a failed ungetwc leaves the stream as it
 * was (libc-conf-1). */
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
        if (ungetc((unsigned char)bytes[i - 1], stream) == EOF) {
            for (size_t pushed = length - i; pushed > 0; pushed--)
                getc(stream);
            return WEOF;
        }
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

/* The wide printf family (J40). The format is walked here, a conversion
 * at a time. Characters and strings are done here, so that a width or a
 * precision counts characters, as C says (%.1s of "\xc3\x80!" is one
 * character, not one byte of it); every other conversion is a number,
 * printed by the narrow snprintf, whose text is ASCII. */
struct wide_out {
    wchar_t *to;
    size_t size;  /* room at `to`; for a stream, it grows */
    size_t count; /* characters made, whether or not they fitted */
    int grows;
};

static int put_wide(struct wide_out *out, const wchar_t *text, size_t length)
{
    if (out->grows && out->count + length + 1 > out->size) {
        size_t size = (out->count + length + 1) * 2;
        wchar_t *to = realloc(out->to, size * sizeof *to);
        if (to == NULL)
            return -1;
        out->to = to;
        out->size = size;
    }
    for (size_t i = 0; i < length; i++, out->count++)
        if (out->count < out->size)
            out->to[out->count] = text[i];
    return 0;
}

static int put_padding(struct wide_out *out, size_t count)
{
    while (count-- > 0)
        if (put_wide(out, L" ", 1) < 0)
            return -1;
    return 0;
}

/* `text` in a field of `width`, on its left if `left`. */
static int put_field(struct wide_out *out, const wchar_t *text, size_t length, size_t width, int left)
{
    size_t padding = width > length ? width - length : 0;
    if (!left && put_padding(out, padding) < 0)
        return -1;
    if (put_wide(out, text, length) < 0)
        return -1;
    return left ? put_padding(out, padding) : 0;
}

enum { PLAIN, HH, H, L, LL, J, Z, T, BIG_L };

static int wide_format(struct wide_out *out, const wchar_t *format, va_list *arguments)
{
    for (const wchar_t *f = format; *f != 0; f++) {
        if (*f != L'%') {
            if (put_wide(out, f, 1) < 0)
                return -1;
            continue;
        }
        /* %[flags][width][.precision][length]conversion, kept as narrow
         * text for snprintf, the stars made numbers. */
        char spec[64];
        size_t n = 0;
        spec[n++] = '%';
        f++;
        int left = 0;
        while (*f != 0 && wcschr(L"-+ #0'", *f) != NULL) {
            left |= *f == L'-';
            if (n < 20)
                spec[n++] = (char)*f;
            f++;
        }
        long width = 0, precision = -1;
        if (*f == L'*') {
            width = va_arg(*arguments, int);
            if (width < 0) {
                left = 1;
                width = -width;
                spec[n++] = '-';
            }
            f++;
        } else
            while (*f >= L'0' && *f <= L'9')
                width = width * 10 + (*f++ - L'0');
        if (width > 0)
            n += (size_t)snprintf(spec + n, sizeof spec - n, "%ld", width);
        if (*f == L'.') {
            f++;
            precision = 0;
            if (*f == L'*') {
                precision = va_arg(*arguments, int);
                f++;
            } else
                while (*f >= L'0' && *f <= L'9')
                    precision = precision * 10 + (*f++ - L'0');
            if (precision >= 0)
                n += (size_t)snprintf(spec + n, sizeof spec - n, ".%ld", precision);
        }
        int length = PLAIN;
        switch (*f) {
        case L'h': length = f[1] == L'h' ? (f++, HH) : H; f++; break;
        case L'l': length = f[1] == L'l' ? (f++, LL) : L; f++; break;
        case L'j': length = J; f++; break;
        case L'z': length = Z; f++; break;
        case L't': length = T; f++; break;
        case L'L': length = BIG_L; f++; break;
        }
        wchar_t conversion = *f;
        if (conversion == 0)
            break;
        char number[512];
        int made;
        switch (conversion) {
        case L'%':
            if (put_wide(out, L"%", 1) < 0)
                return -1;
            continue;
        case L'c': {
            wchar_t c;
            if (length == L)
                c = (wchar_t)va_arg(*arguments, wint_t);
            else {
                wint_t w = btowc(va_arg(*arguments, int));
                if (w == WEOF) {
                    errno = EILSEQ;
                    return -1;
                }
                c = (wchar_t)w;
            }
            if (put_field(out, &c, 1, (size_t)width, left) < 0)
                return -1;
            continue;
        }
        case L's': {
            if (length == L) {
                const wchar_t *text = va_arg(*arguments, const wchar_t *);
                if (text == NULL)
                    text = L"(null)";
                size_t count = precision >= 0 ? wcsnlen(text, (size_t)precision) : wcslen(text);
                if (put_field(out, text, count, (size_t)width, left) < 0)
                    return -1;
                continue;
            }
            /* A narrow string: its characters, as many as the precision
             * says - whole ones. */
            const char *text = va_arg(*arguments, const char *);
            if (text == NULL)
                text = "(null)";
            size_t room = strlen(text) + 1;
            wchar_t *wide = malloc(room * sizeof *wide);
            if (wide == NULL)
                return -1;
            mbstate_t state = {0};
            size_t count = 0;
            for (const char *at = text; *at != 0 && (precision < 0 || count < (size_t)precision);) {
                size_t used = mbrtowc(&wide[count], at, strlen(at), &state);
                if (used == (size_t)-1 || used == (size_t)-2) {
                    free(wide);
                    errno = EILSEQ;
                    return -1;
                }
                at += used;
                count++;
            }
            int failed = put_field(out, wide, count, (size_t)width, left);
            free(wide);
            if (failed < 0)
                return -1;
            continue;
        }
        case L'n': {
            void *to = va_arg(*arguments, void *);
            switch (length) {
            case HH: *(signed char *)to = (signed char)out->count; break;
            case H: *(short *)to = (short)out->count; break;
            case L: *(long *)to = (long)out->count; break;
            case LL: case BIG_L: *(long long *)to = (long long)out->count; break;
            case J: *(intmax_t *)to = (intmax_t)out->count; break; /* these two stored an int (libc-conf-1's review) */
            case T: *(ptrdiff_t *)to = (ptrdiff_t)out->count; break;
            case Z: *(size_t *)to = out->count; break;
            default: *(int *)to = (int)out->count; break;
            }
            continue;
        }
        case L'd': case L'i': case L'o': case L'u': case L'x': case L'X':
            /* Integers: as their type, then printed as a long long. */
            n += (size_t)snprintf(spec + n, sizeof spec - n, "ll%c", (char)conversion);
            if (conversion == L'd' || conversion == L'i') {
                long long value;
                switch (length) {
                case L: value = va_arg(*arguments, long); break;
                case LL: value = va_arg(*arguments, long long); break;
                case J: value = va_arg(*arguments, long long); break;
                case Z: case T: value = va_arg(*arguments, long); break;
                case HH: value = (signed char)va_arg(*arguments, int); break;
                case H: value = (short)va_arg(*arguments, int); break;
                default: value = va_arg(*arguments, int); break;
                }
                made = snprintf(number, sizeof number, spec, value);
            } else {
                unsigned long long value;
                switch (length) {
                case L: value = va_arg(*arguments, unsigned long); break;
                case LL: case J: value = va_arg(*arguments, unsigned long long); break;
                case Z: case T: value = va_arg(*arguments, unsigned long); break;
                case HH: value = (unsigned char)va_arg(*arguments, unsigned); break;
                case H: value = (unsigned short)va_arg(*arguments, unsigned); break;
                default: value = va_arg(*arguments, unsigned); break;
                }
                made = snprintf(number, sizeof number, spec, value);
            }
            break;
        case L'f': case L'F': case L'e': case L'E': case L'g': case L'G': case L'a': case L'A':
            if (length == BIG_L) {
                n += (size_t)snprintf(spec + n, sizeof spec - n, "L%c", (char)conversion);
                made = snprintf(number, sizeof number, spec, va_arg(*arguments, long double));
            } else {
                spec[n++] = (char)conversion;
                spec[n] = 0;
                made = snprintf(number, sizeof number, spec, va_arg(*arguments, double));
            }
            break;
        case L'p':
            spec[n++] = 'p';
            spec[n] = 0;
            made = snprintf(number, sizeof number, spec, va_arg(*arguments, void *));
            break;
        default:
            errno = EINVAL;
            return -1;
        }
        if (made < 0 || (size_t)made >= sizeof number) {
            errno = EOVERFLOW;
            return -1;
        }
        for (int i = 0; i < made; i++) {
            wchar_t c = (wchar_t)(unsigned char)number[i];
            if (put_wide(out, &c, 1) < 0)
                return -1;
        }
    }
    return 0;
}

int vswprintf(wchar_t *to, size_t size, const wchar_t *format, va_list arguments)
{
    struct wide_out out = {to, size, 0, 0};
    va_list copy;
    va_copy(copy, arguments);
    int failed = wide_format(&out, format, &copy);
    va_end(copy);
    if (failed < 0)
        return -1;
    /* As much as fits, ended; and -1 if that was not all of it (unlike
     * snprintf, swprintf says no count for what did not fit). */
    if (out.count >= size) {
        if (size > 0)
            to[size - 1] = 0;
        errno = EOVERFLOW;
        return -1;
    }
    to[out.count] = 0;
    return (int)out.count;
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
    struct wide_out out = {NULL, 0, 0, 1};
    va_list copy;
    va_copy(copy, arguments);
    int failed = wide_format(&out, format, &copy);
    va_end(copy);
    if (failed < 0) {
        free(out.to);
        return -1;
    }
    /* Each character out as UTF-8, as fputwc puts it. */
    for (size_t i = 0; i < out.count; i++)
        if (fputwc(out.to[i], stream) == WEOF) {
            free(out.to);
            return -1;
        }
    free(out.to);
    return (int)out.count;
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
