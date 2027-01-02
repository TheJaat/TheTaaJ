/* langinfo.h - single facts about the locale, by number: nl_langinfo
 * (CODESET) is the name of its character set. Of the one locale, "C".
 * (libc/c/locale.c) */
#ifndef _LANGINFO_H
#define _LANGINFO_H

#ifdef __cplusplus
extern "C" {
#endif

#ifndef __TAAJ_NL_ITEM /* nl_types.h has it too */
#define __TAAJ_NL_ITEM
typedef int nl_item;
#endif

#define CODESET   0 /* "ASCII": "C" has a byte per character */
#define RADIXCHAR 1 /* "." */
#define THOUSEP   2 /* "" */
#define D_T_FMT   3 /* strftime's format for %c */
#define D_FMT     4 /* for %x */
#define T_FMT     5 /* for %X */
#define T_FMT_AMPM 6 /* for %r: "%I:%M:%S %p" */
#define AM_STR    7 /* "AM" */
#define PM_STR    8 /* "PM" */
/* The names of the days and months (J86): the short ones, then the full
 * ones right after - musl's strptime reads them as one run. */
#define ABDAY_1 9
#define ABDAY_2 10
#define ABDAY_3 11
#define ABDAY_4 12
#define ABDAY_5 13
#define ABDAY_6 14
#define ABDAY_7 15
#define DAY_1 16
#define DAY_2 17
#define DAY_3 18
#define DAY_4 19
#define DAY_5 20
#define DAY_6 21
#define DAY_7 22
#define ABMON_1 23
#define ABMON_2 24
#define ABMON_3 25
#define ABMON_4 26
#define ABMON_5 27
#define ABMON_6 28
#define ABMON_7 29
#define ABMON_8 30
#define ABMON_9 31
#define ABMON_10 32
#define ABMON_11 33
#define ABMON_12 34
#define MON_1 35
#define MON_2 36
#define MON_3 37
#define MON_4 38
#define MON_5 39
#define MON_6 40
#define MON_7 41
#define MON_8 42
#define MON_9 43
#define MON_10 44
#define MON_11 45
#define MON_12 46
/* POSIX's money and answer items (K264: Python's locale module). */
#define CRNCYSTR  47 /* "-": "C" has no currency symbol (as glibc says) */
#define YESEXPR   48 /* "^[yY]" */
#define NOEXPR    49 /* "^[nN]" */
/* The era and the other digits (XSI): neither locale has either, so
 * each is "" - POSIX's answer for an item a locale does not give. */
#define ERA         50
#define ERA_D_FMT   51
#define ERA_D_T_FMT 52
#define ERA_T_FMT   53
#define ALT_DIGITS  54

#include <bits/locale_t.h>

/* The fact asked for, as a string that belongs to the library; "" for
 * an item it does not know. */
char *nl_langinfo(nl_item item);
/* The same fact of `locale` (POSIX 2008): nl_langinfo's answer for
 * any object. The two locales differ only in CODESET, and text is read
 * by the program's locale whatever object is used (locale.h), so the
 * program's CODESET is the true one. */
char *nl_langinfo_l(nl_item item, locale_t locale);

#ifdef __cplusplus
}
#endif

#endif
