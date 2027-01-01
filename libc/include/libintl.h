/* libintl.h - gettext's functions (webkit-1, for GLib). TheTaaJ has no
 * message catalogs: every message is its own translation, in every
 * locale - gettext(m) gives m, ngettext(one, many, n) gives one when n
 * is 1 and many otherwise - as GNU gettext and musl do for a message no
 * catalog holds. libc/c/intl.c.
 *
 * textdomain, bindtextdomain and bind_textdomain_codeset keep what they
 * are told (the domain a program names, the directory each domain is
 * bound to), so a program that asks gets its answer back, though no
 * catalog is ever read:
 *   textdomain(NULL)        the current domain, "messages" at first
 *   textdomain("")          back to "messages"
 *   textdomain(name)        name, copied, is the domain; NULL with ENOMEM
 *                           if there is no memory for it
 *   bindtextdomain(d, dir)  dir, copied, for domain d; with dir NULL, d's
 *                           directory, or NULL if none was bound. d NULL
 *                           or empty: NULL with EINVAL. At most 64
 *                           domains: past that, NULL with ENOMEM
 *   bind_textdomain_codeset(d, codeset)
 *                           "UTF-8", the only encoding messages come in,
 *                           for codeset NULL or "UTF-8" (in any case);
 *                           for another, NULL with EINVAL. d NULL or
 *                           empty: NULL with EINVAL
 * The strings returned are the library's, valid until the same call for
 * the same domain changes them; all are safe from several threads. */
#ifndef _LIBINTL_H
#define _LIBINTL_H

#ifdef __cplusplus
extern "C" {
#endif

/* format_arg, as glibc marks them: printf(gettext("%d"), n) is checked
 * as printf("%d", n) would be. */
#if defined(__GNUC__) || defined(__clang__)
#define __TAAJ_FORMAT_ARG(n) __attribute__((__format_arg__(n)))
#else
#define __TAAJ_FORMAT_ARG(n)
#endif

char *gettext(const char *msgid) __TAAJ_FORMAT_ARG(1);
char *dgettext(const char *domainname, const char *msgid) __TAAJ_FORMAT_ARG(2);
char *dcgettext(const char *domainname, const char *msgid, int category) __TAAJ_FORMAT_ARG(2);
char *ngettext(const char *msgid, const char *msgid_plural, unsigned long n) __TAAJ_FORMAT_ARG(1) __TAAJ_FORMAT_ARG(2);
char *dngettext(const char *domainname, const char *msgid, const char *msgid_plural, unsigned long n)
    __TAAJ_FORMAT_ARG(2) __TAAJ_FORMAT_ARG(3);
char *dcngettext(const char *domainname, const char *msgid, const char *msgid_plural, unsigned long n, int category)
    __TAAJ_FORMAT_ARG(2) __TAAJ_FORMAT_ARG(3);
char *textdomain(const char *domainname);
char *bindtextdomain(const char *domainname, const char *dirname);
char *bind_textdomain_codeset(const char *domainname, const char *codeset);

#ifdef __cplusplus
}
#endif

#endif
