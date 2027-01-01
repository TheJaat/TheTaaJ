/* crypt_internal.h - TheTaaJ's: what musl's internal crypt.h
 * (src/include/crypt.h) gives crypt.c and crypt_r.c - the public
 * <crypt.h>, and each hash's function, hidden in the library. */
#ifndef _TAAJ_CRYPT_INTERNAL_H
#define _TAAJ_CRYPT_INTERNAL_H

#include <crypt.h>
#include "musl.h"

hidden char *__crypt_r(const char *, const char *, struct crypt_data *);

hidden char *__crypt_des(const char *, const char *, char *);
hidden char *__crypt_md5(const char *, const char *, char *);
hidden char *__crypt_blowfish(const char *, const char *, char *);
hidden char *__crypt_sha256(const char *, const char *, char *);
hidden char *__crypt_sha512(const char *, const char *, char *);

#endif
