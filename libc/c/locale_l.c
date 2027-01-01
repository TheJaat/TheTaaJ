/* locale_l.c - POSIX 2008's *_l functions for <ctype.h>, <string.h>,
 * <strings.h>, <time.h> and <wchar.h>: each the function without _l,
 * in a locale given rather than the program's (libc-conf-1).
 *
 * That is exact, not an approximation, because TheTaaJ's two locales
 * ("C" and the UTF-8 one, locale.h) differ only in how many bytes a
 * character takes: a byte's class and case (ASCII in both: a byte above
 * 0x7f is no letter in either), the order of strings (by their codes),
 * the messages (English) and strftime's names are the same in both. So
 * the locale passed changes nothing here. nl_langinfo_l is in locale.c:
 * CODESET, where the two differ, is the program's there too, since text
 * is converted by the program's locale whatever object is used. */

#include <ctype.h>
#include <locale.h>
#include <string.h>
#include <strings.h>
#include <time.h>
#include <wchar.h>

int isalnum_l(int c, locale_t locale) { (void)locale; return isalnum(c); }
int isalpha_l(int c, locale_t locale) { (void)locale; return isalpha(c); }
int isblank_l(int c, locale_t locale) { (void)locale; return isblank(c); }
int iscntrl_l(int c, locale_t locale) { (void)locale; return iscntrl(c); }
int isdigit_l(int c, locale_t locale) { (void)locale; return isdigit(c); }
int isgraph_l(int c, locale_t locale) { (void)locale; return isgraph(c); }
int islower_l(int c, locale_t locale) { (void)locale; return islower(c); }
int isprint_l(int c, locale_t locale) { (void)locale; return isprint(c); }
int ispunct_l(int c, locale_t locale) { (void)locale; return ispunct(c); }
int isspace_l(int c, locale_t locale) { (void)locale; return isspace(c); }
int isupper_l(int c, locale_t locale) { (void)locale; return isupper(c); }
int isxdigit_l(int c, locale_t locale) { (void)locale; return isxdigit(c); }
int tolower_l(int c, locale_t locale) { (void)locale; return tolower(c); }
int toupper_l(int c, locale_t locale) { (void)locale; return toupper(c); }

int strcoll_l(const char *a, const char *b, locale_t locale)
{
    (void)locale;
    return strcoll(a, b);
}

size_t strxfrm_l(char *to, const char *from, size_t size, locale_t locale)
{
    (void)locale;
    return strxfrm(to, from, size);
}

char *strerror_l(int code, locale_t locale)
{
    (void)locale;
    return strerror(code);
}

int strcasecmp_l(const char *a, const char *b, locale_t locale)
{
    (void)locale;
    return strcasecmp(a, b);
}

int strncasecmp_l(const char *a, const char *b, size_t n, locale_t locale)
{
    (void)locale;
    return strncasecmp(a, b, n);
}

size_t strftime_l(char *to, size_t size, const char *format, const struct tm *t, locale_t locale)
{
    (void)locale;
    return strftime(to, size, format, t);
}

int wcscoll_l(const wchar_t *a, const wchar_t *b, locale_t locale)
{
    (void)locale;
    return wcscoll(a, b);
}

size_t wcsxfrm_l(wchar_t *to, const wchar_t *from, size_t size, locale_t locale)
{
    (void)locale;
    return wcsxfrm(to, from, size);
}
