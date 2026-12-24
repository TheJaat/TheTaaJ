/* alloca.h - alloca(size): size bytes on the calling function's stack,
 * given back when it returns. Not C's or POSIX's, but every Unix has it
 * (glibc's and musl's stdlib.h include this), and ported code uses it:
 * Mesa's NIR and GL front end (mesa-1). The compiler's own (clang's, and
 * tcc's, whose tccdefs.h has __builtin_alloca too): it moves the stack
 * pointer, and with TAAJ_STACK_FLAGS' -fstack-clash-protection clang
 * touches each page of a big one in order, as for any frame. */
#ifndef _ALLOCA_H
#define _ALLOCA_H

#include <stddef.h>

#undef alloca
#define alloca(size) __builtin_alloca(size)

#endif
