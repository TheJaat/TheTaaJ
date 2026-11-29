/* uchar.h - UTF-16 and UTF-32 characters (C11). Only the types so far:
 * mbstate_t, which C++'s library finds here when it is built without
 * wide characters, and char16_t and char32_t, which in C++ are words
 * of the language and need no typedef. */
#ifndef _UCHAR_H
#define _UCHAR_H

#include <bits/types/mbstate_t.h>

#ifndef __cplusplus
typedef unsigned short char16_t;
typedef unsigned int char32_t;
#endif

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Between UTF-8 and UTF-16 or UTF-32, a character at a time (J11; musl's). */
size_t mbrtoc16(char16_t *out, const char *text, size_t length, mbstate_t *state);
size_t c16rtomb(char *out, char16_t c, mbstate_t *state);
size_t mbrtoc32(char32_t *out, const char *text, size_t length, mbstate_t *state);
size_t c32rtomb(char *out, char32_t c, mbstate_t *state);

#ifdef __cplusplus
}
#endif

#endif
