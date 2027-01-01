/* ctype.h - what kind of character a byte is.
 *
 * Each takes a byte as a number from 0 to 255, or EOF - which is what
 * getc returns, so its answer can be passed straight in. A plain char
 * that may be negative must be cast first:
 *
 *     isalpha((unsigned char)text[n])
 *
 * The characters are ASCII's. Bytes from 128 up are none of these
 * things: text here is UTF-8, where they are pieces of a longer
 * character, and one piece alone is not a letter. */
#ifndef _CTYPE_H
#define _CTYPE_H

#ifdef __cplusplus
extern "C" {
#endif

int isalpha(int c);  /* a letter */
int isdigit(int c);  /* 0 to 9 */
int isalnum(int c);  /* a letter or a digit */
int isupper(int c);  /* A to Z */
int islower(int c);  /* a to z */
int isxdigit(int c); /* a digit of a hexadecimal number */
int isspace(int c);  /* a space, a tab, a new line, and the three like it */
int isblank(int c);  /* a space or a tab */
int isprint(int c);  /* takes room on the screen, the space included */
int isgraph(int c);  /* the same, without the space */
int ispunct(int c);  /* printed, and not a letter, a digit or a space */
int iscntrl(int c);  /* not printed: below the space, and 127 */

/* The other case of a letter; anything else as it was. */
int toupper(int c);
/* POSIX: is c one of the 128 ASCII codes; and c made into one. */
int isascii(int c);
int toascii(int c);
int tolower(int c);

/* The same in a given locale (POSIX 2008): a byte's class and case are
 * the same in both of TheTaaJ's locales (ASCII, locale.h), so these
 * answer as the functions above (libc/c/locale_l.c). */
#include <bits/locale_t.h>
int isalnum_l(int c, locale_t locale);
int isalpha_l(int c, locale_t locale);
int isblank_l(int c, locale_t locale);
int iscntrl_l(int c, locale_t locale);
int isdigit_l(int c, locale_t locale);
int isgraph_l(int c, locale_t locale);
int islower_l(int c, locale_t locale);
int isprint_l(int c, locale_t locale);
int ispunct_l(int c, locale_t locale);
int isspace_l(int c, locale_t locale);
int isupper_l(int c, locale_t locale);
int isxdigit_l(int c, locale_t locale);
int tolower_l(int c, locale_t locale);
int toupper_l(int c, locale_t locale);

#ifdef __cplusplus
}
#endif

#endif
