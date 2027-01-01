/* bits/locale_t.h - locale_t, the locale object (locale.h says what it
 * is), alone: the headers whose *_l functions take one - ctype.h,
 * string.h, strings.h, time.h, langinfo.h, monetary.h - give the type
 * without all of locale.h, as POSIX says. */
#ifndef _BITS_LOCALE_T_H
#define _BITS_LOCALE_T_H

typedef struct __locale_struct *locale_t;

#endif
