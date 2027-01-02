/* monetary.c - strfmon and strfmon_l (monetary.h says what they do):
 * money as POSIX's "C" locale writes it, the only way TheTaaJ's locales
 * write it - no currency symbol, no grouping, '.' before the decimals. */

#include <errno.h>
#include <locale.h>
#include <monetary.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>

/* One conversion, its flags and sizes read from *format (just past the
 * '%'), its text written into `out` (room for `room`); its length, or
 * -1 (errno E2BIG or EINVAL). */
static ssize_t one(char *out, size_t room, const char **format, double amount)
{
    const char *f = *format;
    char fill = ' ';
    int parentheses = 0, left = 0;
    for (;; f++) {
        if (*f == '=') {
            if (f[1] == '\0')
                goto bad;
            fill = *++f;
        } else if (*f == '(') {
            parentheses = 1;
        } else if (*f == '-') {
            left = 1;
        } else if (*f != '^' && *f != '+' && *f != '!') {
            break;
        }
    }
    size_t width = 0, left_digits = 0, decimals = 2;
    int has_left = 0;
    for (; *f >= '0' && *f <= '9'; f++)
        if ((width = width * 10 + (size_t)(*f - '0')) > 4096)
            goto bad;
    if (*f == '#') {
        has_left = 1;
        for (f++; *f >= '0' && *f <= '9'; f++)
            if ((left_digits = left_digits * 10 + (size_t)(*f - '0')) > 4096)
                goto bad;
    }
    if (*f == '.') {
        decimals = 0;
        for (f++; *f >= '0' && *f <= '9'; f++)
            if ((decimals = decimals * 10 + (size_t)(*f - '0')) > 4096)
                goto bad;
    }
    if (*f != 'i' && *f != 'n')
        goto bad;
    *format = f + 1;

    int negative = amount < 0;
    char digits[5200];
    int n = snprintf(digits, sizeof digits, "%.*f", (int)decimals, negative ? -amount : amount);
    if (n < 0 || (size_t)n >= sizeof digits)
        goto too_big;
    /* The digits before the point, padded to #left with the fill. */
    size_t whole = strcspn(digits, ".");
    size_t pad = has_left && left_digits > whole ? left_digits - whole : 0;
    /* Before and after the number: the sign, or parentheses; with #left
     * a positive amount gets spaces in their place, so positive and
     * negative amounts line up (POSIX). */
    const char *before = negative ? (parentheses ? "(" : "-") : (has_left ? " " : "");
    const char *after = negative && parentheses ? ")" : (has_left && parentheses ? " " : "");
    size_t length = strlen(before) + pad + (size_t)n + strlen(after);
    size_t total = length < width ? width : length;
    if (total >= room)
        goto too_big;
    size_t at = 0;
    if (!left)
        for (; at < total - length; at++)
            out[at] = ' ';
    memcpy(out + at, before, strlen(before));
    at += strlen(before);
    memset(out + at, fill, pad);
    at += pad;
    memcpy(out + at, digits, (size_t)n);
    at += (size_t)n;
    memcpy(out + at, after, strlen(after));
    at += strlen(after);
    while (at < total)
        out[at++] = ' ';
    return (ssize_t)total;
bad:
    errno = EINVAL;
    return -1;
too_big:
    errno = E2BIG;
    return -1;
}

static ssize_t format_money(char *to, size_t size, const char *format, va_list arguments)
{
    size_t at = 0;
    while (*format) {
        if (*format != '%' || format[1] == '%') {
            if (at + 1 >= size) {
                errno = E2BIG;
                return -1;
            }
            to[at++] = *format;
            format += *format == '%' ? 2 : 1;
            continue;
        }
        format++;
        ssize_t n = one(to + at, size - at, &format, va_arg(arguments, double));
        if (n < 0)
            return -1;
        at += (size_t)n;
    }
    if (at >= size) {
        errno = E2BIG;
        return -1;
    }
    to[at] = '\0';
    return (ssize_t)at;
}

ssize_t strfmon(char *to, size_t size, const char *format, ...)
{
    va_list arguments;
    va_start(arguments, format);
    ssize_t n = format_money(to, size, format, arguments);
    va_end(arguments);
    return n;
}

ssize_t strfmon_l(char *to, size_t size, locale_t locale, const char *format, ...)
{
    (void)locale; /* every locale writes money alike (monetary.h) */
    va_list arguments;
    va_start(arguments, format);
    ssize_t n = format_money(to, size, format, arguments);
    va_end(arguments);
    return n;
}
