/* wordexp.h - words expanded as the shell expands them: wordexp("~/src
 * *.c $CC", &we, 0) gives the fields sh would - variables, `~`, command
 * substitution and arithmetic, splitting, then wildcards. The shell is
 * libc's own (libc/src/sh.rs); a command substitution runs sh, as
 * system() does. J86.
 *
 * Words holding | & ; < > ( ) { } or a new line, not quoted, are refused
 * (WRDE_BADCHAR) - `(` `)` of $( ) and $(( )), and `{` `}` of ${NAME},
 * are words' own. Errors of a command substitution go to standard error
 * whether or not WRDE_SHOWERR is given. */
#ifndef _WORDEXP_H
#define _WORDEXP_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct {
    size_t we_wordc; /* how many fields */
    char **we_wordv; /* we_offs nulls, the fields, a null */
    size_t we_offs;  /* how many nulls first, with WRDE_DOOFFS */
} wordexp_t;

/* Flags - musl's values. */
#define WRDE_DOOFFS  1  /* we_offs nulls before the fields */
#define WRDE_APPEND  2  /* after the fields a call before gave */
#define WRDE_NOCMD   4  /* refuse command substitution: WRDE_CMDSUB */
#define WRDE_REUSE   8  /* free what a call before gave, first */
#define WRDE_SHOWERR 16 /* (errors are always shown) */
#define WRDE_UNDEF   32 /* a variable used that is not set: WRDE_BADVAL */

/* What wordexp returns, other than 0. */
#define WRDE_NOSYS  -1
#define WRDE_NOSPACE 1
#define WRDE_BADCHAR 2
#define WRDE_BADVAL  3
#define WRDE_CMDSUB  4
#define WRDE_SYNTAX  5

int wordexp(const char *__restrict words, wordexp_t *__restrict result, int flags);
void wordfree(wordexp_t *result);

#ifdef __cplusplus
}
#endif

#endif
