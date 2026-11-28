/* locale_impl.h - what musl's multibyte functions ask of its locale
 * implementation (internal.h includes it), and nothing else: whether the
 * text is UTF-8 now (J87: setlocale, libc/c/locale.c) - in the "C" locale
 * a byte is a character, and one above 0x7f becomes the code unit musl
 * gives it (0xdf80 and up) - MB_CUR_MAX (stdlib.h), and LCTRANS_CUR for
 * regerror. */
#ifndef _TAAJ_LOCALE_IMPL_H
#define _TAAJ_LOCALE_IMPL_H

#include <stdlib.h>

extern int __taaj_utf8;
extern _Thread_local int __taaj_utf8_here;
#define CURRENT_UTF8 (__taaj_utf8 || __taaj_utf8_here)

/* A message in the current locale's language (regerror's): there are no
 * translations, so the message as it is. */
#define LCTRANS_CUR(message) (message)

#endif
