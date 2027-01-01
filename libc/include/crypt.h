/* crypt.h - one-way hashes of passwords, as Unix keeps them
 * (libc/c/musl/crypt*.c, musl's): crypt(key, setting) hashes `key` by
 * the method and salt `setting` names - "$1$" MD5, "$2a$"/"$2b$"/"$2x$"/
 * "$2y$" bcrypt, "$5$" SHA-256, "$6$" SHA-512, "_" and eight characters
 * BSD's extended DES, two characters of salt the old DES - and returns
 * the setting and the hash, in static
 * storage that the next call overwrites (crypt_r: in *data, which may
 * be used by one thread at a time). A setting it cannot use gives a
 * string that no hash equals ("*", or "x" if the setting starts with
 * '*'), never NULL. For
 * programs that check hashes made elsewhere: TheTaaJ's own logins do
 * not use it. */
#ifndef _CRYPT_H
#define _CRYPT_H

#ifdef __cplusplus
extern "C" {
#endif

struct crypt_data {
    int initialized;
    char __buf[256];
};

char *crypt(const char *key, const char *setting);
char *crypt_r(const char *key, const char *setting, struct crypt_data *data);

#ifdef __cplusplus
}
#endif

#endif
