/* string.h - strings, and plain memory.
 *
 * A string is bytes ending in a zero byte. Nothing records its length;
 * these functions walk to the zero. The mem functions are told a
 * length instead and do not care what the bytes are.
 *
 * Where one copies, the room at the destination is the caller's to
 * have got right. Nothing checks it. */
#ifndef _STRING_H
#define _STRING_H

#ifdef __cplusplus
extern "C" {
#endif

#include <stddef.h>

/* Memory. memcpy's two blocks must not overlap; memmove's may. */
void *memcpy(void *to, const void *from, size_t count);
void *memmove(void *to, const void *from, size_t count);
void *memset(void *to, int byte, size_t count);
int memcmp(const void *a, const void *b, size_t count);
void *memchr(const void *in, int byte, size_t count);

/* Length: the bytes before the zero. strnlen looks at no more than max. */
size_t strlen(const char *s);
size_t strnlen(const char *s, size_t max);

/* Comparing: negative, zero or positive as a sorts before, the same
 * as, or after b. strncmp looks at no more than count bytes. */
int strcmp(const char *a, const char *b);
int strncmp(const char *a, const char *b, size_t count);

/* Copying. strncpy writes exactly count bytes, padding with zeros -
 * and writes no zero at all if from is count bytes or longer. */
char *strcpy(char *to, const char *from);
char *strncpy(char *to, const char *from, size_t count);

/* Adding from to the end of to. strncat adds at most count bytes, and
 * always a zero after them. */
char *strcat(char *to, const char *from);
char *strncat(char *to, const char *from, size_t count);

/* Finding: the address of what was found, or NULL. */
char *strchr(const char *s, int byte);    /* the first byte */
char *strrchr(const char *s, int byte);   /* the last */
char *strstr(const char *in, const char *find);
/* J86, musl's (libc/c/musl): the first `needle` in `haystack` - bytes,
 * not strings; splitting a string into words at `separators` (strtok
 * keeps its place in itself, strtok_r in *place); and comparing names
 * with numbers in them as people read them ("file9" before "file10"). */
void *memmem(const void *haystack, size_t haystack_length, const void *needle, size_t needle_length);
char *strtok(char *text, const char *separators);
char *strtok_r(char *text, const char *separators, char **place);
int strverscmp(const char *a, const char *b);

/* How many bytes at the start of s are all in set (strspn), or none of
 * them in set (strcspn). line[strcspn(line, "\n")] = 0 cuts a line at
 * its new line. */
size_t strspn(const char *s, const char *set);
size_t strcspn(const char *s, const char *set);

/* Where in s the first byte that is in set is, or NULL. */
char *strpbrk(const char *s, const char *set);

/* What an errno value means, in words. The string is the library's. */
char *strerror(int code);

/* strerror into buffer (size bytes): 0, or ERANGE if the message does
 * not fit - as much of it as does is there, ending in a zero. POSIX's
 * form, returning a number (not GNU's, which returns the string). */
int strerror_r(int code, char *buffer, size_t size);

/* What a signal (signal.h) is, in words: "interrupted", "bad memory
 * access", ... The string is the library's: not to be changed. */
char *strsignal(int signal);

/* A copy of s in memory from malloc, to be freed; NULL if none.
 * strndup copies at most n bytes of it, and a zero. */
char *strdup(const char *s);
char *strndup(const char *s, size_t n);

/* strcpy, returning where the zero went: the end of `to`. */
char *stpcpy(char *to, const char *from);

/* Comparing as the locale orders letters - in "C", the only locale,
 * as strcmp does (libc/c/locale.c). strxfrm copies `from` into `to` in
 * a form strcmp orders the same way, and returns its length. */
int strcoll(const char *a, const char *b);
size_t strxfrm(char *to, const char *from, size_t size);

/* The same, and strerror, in a given locale (POSIX 2008): the same
 * answers in both of TheTaaJ's locales (locale.h; libc/c/locale_l.c). */
#include <bits/locale_t.h>
int strcoll_l(const char *a, const char *b, locale_t locale);
size_t strxfrm_l(char *to, const char *from, size_t size, locale_t locale);
char *strerror_l(int code, locale_t locale);

/* memccpy: copies from `from` until the byte c has been copied, or n
 * bytes: a pointer just past c in `to`, or NULL if c was not among
 * them. stpncpy: strncpy, returning a pointer to the first zero it
 * wrote in `to` (to + n if it wrote none). (libc/c/posix.c) */
void *memccpy(void *to, const void *from, int c, size_t n);
char *stpncpy(char *to, const char *from, size_t n);

/* strlcpy and strlcat (the BSDs', POSIX 2024's): copy or append at most
 * size - 1 bytes and always end `to` with a zero (strlcat: if it had
 * one within `size`), returning the length they tried to make -
 * strlen(from), or the two lengths added - so a result of size or more
 * means it was cut. Weak, so a program's own of either wins. */
size_t strlcpy(char *to, const char *from, size_t size);
size_t strlcat(char *to, const char *from, size_t size);

#ifdef __cplusplus
}
#endif

/* strcasecmp and strncasecmp are POSIX's <strings.h>, but glibc's and
 * musl's <string.h> declare them too, and C code written on those calls
 * them with only <string.h> (NetSurf's libcss, parse/mq.c; netsurf-1). */
#include <strings.h>

#endif
