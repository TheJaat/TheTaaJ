/* strings.h - comparing text without regard to case (ASCII letters). */

#ifndef _STRINGS_H
#define _STRINGS_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

int strcasecmp(const char *a, const char *b);
int strncasecmp(const char *a, const char *b, size_t n);

/* The same in a given locale (POSIX 2008): a letter's case is the same
 * in both of TheTaaJ's locales (locale.h; libc/c/locale_l.c). */
#include <bits/locale_t.h>
int strcasecmp_l(const char *a, const char *b, locale_t locale);
int strncasecmp_l(const char *a, const char *b, size_t n, locale_t locale);

/* The place of the lowest bit set, 1 for bit 0; 0 if none is
 * (libc/c/posix.c). ffsl and ffsll, for long and long long, are
 * glibc's and POSIX 2024's. */
int ffs(int value);
int ffsl(long value);
int ffsll(long long value);

#ifdef __cplusplus
}
#endif

#endif
