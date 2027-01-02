/* compat.h - what sc's ./configure writes on a POSIX system with
 * PDCurses (ports/sc, office-1): curses.h, and the prototypes of
 * strlcpy and strlcat, which sc then supplies itself (compat.c). TheTaaJ's
 * libc has had both since libc-conf-1, weak (libc/c/posix.c), so sc's own
 * still win at the link; this file is kept as configure wrote it. tools/
 * build-sc.sh copies it into sc's tree, and passes the HAVE_* definitions
 * configure would have found. */
#ifndef _XOPEN_SOURCE_EXTENDED
# define _XOPEN_SOURCE_EXTENDED
#endif

#include <curses.h>

#include <sys/types.h>
size_t strlcpy(char *, const char *, size_t);
size_t strlcat(char *, const char *, size_t);
#define _COMPAT_H
