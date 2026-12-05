/*
 * config/config.h - NASM's configuration, written by hand for TheTaaJ
 * (J23); what nasm's ./configure would find, without running it.
 *
 * One file for every build of this port: TheTaaJ's, x86_64 and AArch64
 * (clang, against TheTaaJ's C library, libc/include), and the host's
 * (tools/build-nasm.sh's own nasm, against the host's C library, which
 * the test compares TheTaaJ's output with). So it names only what both
 * C libraries have - C11 and the POSIX calls TheTaaJ's libc declares -
 * and what clang and gcc both do. Anything else is left out, and NASM
 * then uses its own (stdlib/, nasmlib/): mmap (NASM reads a file
 * whole when it cannot map it), canonicalize_file_name, strlcpy,
 * strrchrnul, mempcpy.
 *
 * The byte order is not here: include/compiler.h takes it from the
 * compiler (__BYTE_ORDER__); both CPUs are little-endian.
 * zlib is ports/zlib's (ZLIB_CFLAGS), not NASM's own copy.
 */

#ifndef NASM_CONFIG_CONFIG_H
#define NASM_CONFIG_CONFIG_H

#define PACKAGE_NAME      "nasm"
#define PACKAGE_TARNAME   "nasm"
#define PACKAGE_VERSION   "3.01"
#define PACKAGE_STRING    "nasm 3.01"
#define PACKAGE_BUGREPORT ""
#define PACKAGE_URL       ""

/* The headers: C11's, and the POSIX ones TheTaaJ's libc has. */
#define STDC_HEADERS 1
#define HAVE_INTTYPES_H 1
#define HAVE_STDINT_H 1
#define HAVE_STDIO_H 1
#define HAVE_STDLIB_H 1
#define HAVE_STRING_H 1
#define HAVE_STRINGS_H 1
#define HAVE_STDARG_H 1
#define HAVE_STDBOOL_H 1
#define HAVE_STDNORETURN_H 1
#define HAVE_WCHAR_H 1
#define HAVE_UNISTD_H 1
#define HAVE_FCNTL_H 1
#define HAVE_SYS_TYPES_H 1
#define HAVE_SYS_STAT_H 1
#define HAVE_SYS_RESOURCE_H 1

/* The C language. */
#define HAVE__BOOL 1
#define HAVE_STDC_INLINE 1
#define HAVE_TYPEOF 1
#define HAVE_FUNC_NAME 1
#define HAVE_VARIADIC_MACROS 1
#define HAVE_UINTPTR_T 1
#define HAVE_UINTMAX_T 1
#define HAVE_UNSIGNED_LONG_LONG_INT 1

/* The compiler's built-ins (clang's and gcc's). */
#define HAVE___BUILTIN_BSWAP16 1
#define HAVE___BUILTIN_BSWAP32 1
#define HAVE___BUILTIN_BSWAP64 1
#define HAVE___BUILTIN_CHOOSE_EXPR 1
#define HAVE___BUILTIN_CLZ 1
#define HAVE___BUILTIN_CLZLL 1
#define HAVE___BUILTIN_CONSTANT_P 1
#define HAVE___BUILTIN_EXPECT 1
#define HAVE___BUILTIN_PREFETCH 1

/* Function attributes (autoconf/attribute.h turns them into macros). */
#define HAVE_FUNC_ATTRIBUTE_1_ALLOC_SIZE 1
#define HAVE_FUNC_ATTRIBUTE_2_ALLOC_SIZE 1
#define HAVE_FUNC_ATTRIBUTE_3_FORMAT 1
#define HAVE_FUNC_ATTRIBUTE_COLD 1
#define HAVE_FUNC_ATTRIBUTE_CONST 1
#define HAVE_FUNC_ATTRIBUTE_MALLOC 1
#define HAVE_FUNC_ATTRIBUTE_NORETURN 1
#define HAVE_FUNC_ATTRIBUTE_PURE 1
#define HAVE_FUNC_ATTRIBUTE_RETURNS_NONNULL 1
#define HAVE_FUNC_ATTRIBUTE_SENTINEL 1
#define HAVE_FUNC_ATTRIBUTE_UNUSED 1

/* The C library's functions that both have. */
#define HAVE_SNPRINTF 1
#define HAVE_VSNPRINTF 1
#define HAVE_STRCASECMP 1
#define HAVE_DECL_STRCASECMP 1
#define HAVE_STRNCASECMP 1
#define HAVE_DECL_STRNCASECMP 1
#define HAVE_STRNLEN 1
#define HAVE_DECL_STRNLEN 1
#define HAVE_ISASCII 1
#define HAVE_ISCNTRL 1
#define HAVE_ACCESS 1
#define HAVE_REALPATH 1
#define HAVE_FILENO 1
#define HAVE_FSEEKO 1
#define HAVE_FTRUNCATE 1
#define HAVE_STAT 1
#define HAVE_FSTAT 1
#define HAVE_STRUCT_STAT 1
#define HAVE_S_ISREG 1
#define HAVE_SYSCONF 1
#define HAVE_GETRLIMIT 1

/* The attributes' macros, from the HAVE_FUNC_ATTRIBUTE_ above: what
   configure's config.h ends with too (config.h.in: "Begin unconfig.h"). */
#include "config/unconfig.h"

#endif /* NASM_CONFIG_CONFIG_H */
