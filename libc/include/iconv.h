/* iconv.h - text from one character encoding to another: UTF-8, UTF-16
 * and UTF-32 (each byte order), Latin-1 and the other ISO 8859 and
 * Windows code pages, KOI8, and the East Asian ones (Shift_JIS, EUC-JP,
 * ISO-2022-JP, GB18030, GBK, Big5, EUC-KR). musl's (libc/c/musl), and
 * its header, but for where size_t comes from (J86). */
#ifndef _ICONV_H
#define _ICONV_H

#ifdef __cplusplus
extern "C" {
#endif

#include <stddef.h>

typedef void *iconv_t;

iconv_t iconv_open(const char *, const char *);
size_t iconv(iconv_t, char **__restrict, size_t *__restrict, char **__restrict, size_t *__restrict);
int iconv_close(iconv_t);

#ifdef __cplusplus
}
#endif

#endif
