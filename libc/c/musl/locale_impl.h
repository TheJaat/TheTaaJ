/* locale_impl.h - what musl's multibyte functions ask of its locale
 * implementation (internal.h includes it), and nothing else: whether the
 * text is UTF-8 now (J87: setlocale, libc/c/locale.c) - in the "C" locale
 * a byte is a character, and one above 0x7f becomes the code unit musl
 * gives it (0xdf80 and up) - and MB_CUR_MAX (stdlib.h). */
#ifndef _TAAJ_LOCALE_IMPL_H
#define _TAAJ_LOCALE_IMPL_H

#include <stdlib.h>

extern int __taaj_utf8;
#define CURRENT_UTF8 (__taaj_utf8)

#endif
