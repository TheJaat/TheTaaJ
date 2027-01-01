/* monetary.h - money written as the locale writes it (POSIX, XSI):
 * strfmon (libc/c/monetary.c).
 *
 * Every locale TheTaaJ has ("C" and the UTF-8 one, locale.h) writes
 * money the same way - as POSIX's "C" locale: no currency symbol, no
 * grouping, a '.' before the decimals, a '-' before a negative amount -
 * so strfmon_l's locale changes nothing. Each %[flags][width][#left]
 * [.right](i|n) takes a double: flags =f (f fills the #left digits),
 * ^ (no grouping: there is none anyway), + (the sign, the default), (
 * (a negative amount in parentheses), ! (no currency symbol), - (to the
 * left of the width); .right is the decimals, 2 if not given (the "C"
 * locale gives none). %% is a '%'. -1 with E2BIG if the result and its
 * ending 0 do not fit in `size`; EINVAL for a conversion it does not
 * know. */
#ifndef _MONETARY_H
#define _MONETARY_H

#include <locale.h>
#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

ssize_t strfmon(char *to, size_t size, const char *format, ...);
ssize_t strfmon_l(char *to, size_t size, locale_t locale, const char *format, ...);

#ifdef __cplusplus
}
#endif

#endif
