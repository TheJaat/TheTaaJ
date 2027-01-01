/* wchar.h - wide characters. TheTaaJ's text is UTF-8 in plain chars;
 * a wchar_t is one Unicode code point (J11, below). The types are also
 * used by other headers: C++'s strings keep an mbstate_t ("where a
 * multibyte conversion has got to") in every stream position, wide
 * characters or not. */
#ifndef _WCHAR_H
#define _WCHAR_H

#include <stddef.h>

#include <bits/types/mbstate_t.h>

/* A wide character, or WEOF: one more value than wchar_t holds. */
typedef unsigned int wint_t;
#define WEOF ((wint_t)-1)

/* wchar_t is a signed int on the PC and an unsigned one on AArch64. */
#if defined(__WCHAR_MAX__) && !defined(WCHAR_MAX) /* stdint.h has them too */
#define WCHAR_MAX __WCHAR_MAX__
#if __WCHAR_MAX__ > 0x7fffffff
#define WCHAR_MIN 0U
#else
#define WCHAR_MIN (-__WCHAR_MAX__ - 1)
#endif
#endif


#include <stdio.h> /* FILE, for the wide I/O */
#include <time.h>  /* struct tm, for wcsftime */
#include <locale.h>
#include <stdarg.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Wide characters (J11): a wchar_t is a whole character - a Unicode code
 * point - and text outside is UTF-8, always (MB_CUR_MAX 4; switching
 * locales is J87's). The conversions, the wide string functions and the
 * character classes are musl's (libc/c/musl); wcstol and the wide I/O are
 * TheTaaJ's (libc/c/wide.c). */

/* Between UTF-8 and wide: a character at a time (r: restartable, with
 * the state of a character cut off between calls), or whole strings. */
wint_t btowc(int byte);
int wctob(wint_t c);
int mbsinit(const mbstate_t *state);
size_t mbrlen(const char *text, size_t length, mbstate_t *state);
size_t mbrtowc(wchar_t *out, const char *text, size_t length, mbstate_t *state);
size_t wcrtomb(char *out, wchar_t c, mbstate_t *state);
size_t mbsrtowcs(wchar_t *out, const char **text, size_t length, mbstate_t *state);
size_t mbsnrtowcs(wchar_t *out, const char **text, size_t bytes, size_t length, mbstate_t *state);
size_t wcsrtombs(char *out, const wchar_t **text, size_t length, mbstate_t *state);
size_t wcsnrtombs(char *out, const wchar_t **text, size_t count, size_t length, mbstate_t *state);

/* Wide strings: string.h's, a wchar_t at a time. */
size_t wcslen(const wchar_t *s);
size_t wcsnlen(const wchar_t *s, size_t n);
wchar_t *wcscpy(wchar_t *to, const wchar_t *from);
wchar_t *wcsncpy(wchar_t *to, const wchar_t *from, size_t n);
wchar_t *wcscat(wchar_t *to, const wchar_t *from);
wchar_t *wcsncat(wchar_t *to, const wchar_t *from, size_t n);
int wcscmp(const wchar_t *a, const wchar_t *b);
int wcsncmp(const wchar_t *a, const wchar_t *b, size_t n);
int wcscasecmp(const wchar_t *a, const wchar_t *b);
int wcsncasecmp(const wchar_t *a, const wchar_t *b, size_t n);
int wcscasecmp_l(const wchar_t *a, const wchar_t *b, locale_t locale);
int wcsncasecmp_l(const wchar_t *a, const wchar_t *b, size_t n, locale_t locale);
wchar_t *wcschr(const wchar_t *s, wchar_t c);
wchar_t *wcsrchr(const wchar_t *s, wchar_t c);
wchar_t *wcsstr(const wchar_t *haystack, const wchar_t *needle);
wchar_t *wcswcs(const wchar_t *haystack, const wchar_t *needle);
size_t wcsspn(const wchar_t *s, const wchar_t *accept);
size_t wcscspn(const wchar_t *s, const wchar_t *reject);
wchar_t *wcspbrk(const wchar_t *s, const wchar_t *accept);
wchar_t *wcstok(wchar_t *s, const wchar_t *separators, wchar_t **place);
wchar_t *wcsdup(const wchar_t *s);
wchar_t *wmemchr(const wchar_t *s, wchar_t c, size_t n);
int wmemcmp(const wchar_t *a, const wchar_t *b, size_t n);
wchar_t *wmemcpy(wchar_t *to, const wchar_t *from, size_t n);
wchar_t *wmemmove(wchar_t *to, const wchar_t *from, size_t n);
wchar_t *wmemset(wchar_t *s, wchar_t c, size_t n);

/* How many columns a character takes on a terminal: 0, 1 or 2 (a wide
 * CJK one), -1 for one that does not print. */
int wcwidth(wchar_t c);
int wcswidth(const wchar_t *s, size_t n);

/* Numbers from wide text, as strtol and the rest read narrow text. */
long wcstol(const wchar_t *text, wchar_t **end, int base);
unsigned long wcstoul(const wchar_t *text, wchar_t **end, int base);
long long wcstoll(const wchar_t *text, wchar_t **end, int base);
unsigned long long wcstoull(const wchar_t *text, wchar_t **end, int base);
double wcstod(const wchar_t *text, wchar_t **end);
float wcstof(const wchar_t *text, wchar_t **end);
long double wcstold(const wchar_t *text, wchar_t **end);

/* Wide characters in and out of a stream: UTF-8 in the stream. */
wint_t fgetwc(FILE *stream);
wint_t getwc(FILE *stream);
wint_t getwchar(void);
wint_t fputwc(wchar_t c, FILE *stream);
wint_t putwc(wchar_t c, FILE *stream);
wint_t putwchar(wchar_t c);
wint_t ungetwc(wint_t c, FILE *stream);
wchar_t *fgetws(wchar_t *to, int size, FILE *stream);
int fputws(const wchar_t *s, FILE *stream);
int fwide(FILE *stream, int mode);

/* In order, as the locale says: in the C locale, by their characters'
 * numbers (J40). */
int wcscoll(const wchar_t *a, const wchar_t *b);
size_t wcsxfrm(wchar_t *to, const wchar_t *from, size_t size);
/* The same in a given locale (POSIX 2008): TheTaaJ's two locales order
 * alike (locale.h; libc/c/locale_l.c). */
int wcscoll_l(const wchar_t *a, const wchar_t *b, locale_t locale);
size_t wcsxfrm_l(wchar_t *to, const wchar_t *from, size_t size, locale_t locale);

/* wcpcpy and wcpncpy (POSIX 2008): wcscpy and wcsncpy returning where
 * the copy ends - its terminating zero, or (wcpncpy) `to + n` if the
 * copy filled all n. (libc/c/posix.c) */
wchar_t *wcpcpy(wchar_t *__restrict to, const wchar_t *__restrict from);
wchar_t *wcpncpy(wchar_t *__restrict to, const wchar_t *__restrict from, size_t n);

/* strftime for wide characters (C): the format made multibyte as
 * wcstombs would, given to strftime, and the result made wide as
 * mbstowcs would - so what the locale's LC_CTYPE cannot say in
 * multibyte (a non-ASCII format in "C") gives 0. At most `size` wide
 * characters with the terminating zero; 0 if it did not fit. */
size_t wcsftime(wchar_t *__restrict to, size_t size, const wchar_t *__restrict format, const struct tm *__restrict t);

/* printf's family, wide (J40): printed as the narrow ones print, as
 * UTF-8, and made wide; a width or precision counts bytes, which for
 * ASCII text is characters. swprintf gives -1 if all of it does not fit. */
int swprintf(wchar_t *to, size_t size, const wchar_t *format, ...);
int vswprintf(wchar_t *to, size_t size, const wchar_t *format, va_list arguments);
int fwprintf(FILE *stream, const wchar_t *format, ...);
int vfwprintf(FILE *stream, const wchar_t *format, va_list arguments);
int wprintf(const wchar_t *format, ...);
int vwprintf(const wchar_t *format, va_list arguments);

#ifdef __cplusplus
}
#endif

#endif
