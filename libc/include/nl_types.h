/* nl_types.h - message catalogs (POSIX, XSI): a program's messages in
 * a file per language, asked for by set and number (libc/c/catalog.c).
 *
 * catopen(name, flag) reads a catalog in musl's binary format (what
 * musl's gencat writes; TheTaaJ has no gencat of its own): `name` with
 * a '/' is the file itself; a plain name is looked for along NLSPATH
 * (%N the name, %L the language - LANG, or with NL_CAT_LOCALE the
 * LC_MESSAGES locale's name -, %l %t %c its parts, %% a %). No NLSPATH:
 * ENOENT. A file that is not such a catalog, or whose offsets point
 * outside it, is refused (ENOENT), never trusted. catgets(catd, set,
 * msg, s) gives the message, or `s` - with errno ENOMSG if there is none
 * of that number, EBADF for (nl_catd)-1 or NULL (a failed catopen's).
 * catclose frees it; a catd used after its catclose is undefined, as in
 * POSIX - the EBADF check cannot see it. */
#ifndef _NL_TYPES_H
#define _NL_TYPES_H

#ifdef __cplusplus
extern "C" {
#endif

#define NL_SETD 1
#define NL_CAT_LOCALE 1

/* langinfo.h has it too. */
#ifndef __TAAJ_NL_ITEM
#define __TAAJ_NL_ITEM
typedef int nl_item;
#endif
typedef void *nl_catd;

nl_catd catopen(const char *name, int flag);
char *catgets(nl_catd catd, int set, int message, const char *s);
int catclose(nl_catd catd);

#ifdef __cplusplus
}
#endif

#endif
