/* limits.h - how big the integer types are, and other limits.
 *
 * The C library's own, as stdint.h is: TCC, compiling on TheTaaJ, has
 * none, and both compilers should see the same numbers. LP64 on the
 * 64-bit machines: int 32 bits, long 64; ILP32 on i686 (K175): long 32
 * bits too (stdint.h says how the two are told apart). Whether char is signed differs between the machines -
 * signed on x86_64, unsigned on AArch64 - and the compilers say which
 * (__CHAR_UNSIGNED__). */
#ifndef _LIMITS_H
#define _LIMITS_H

#ifdef __cplusplus
extern "C" {
#endif

#define CHAR_BIT 8
#define SCHAR_MIN (-128)
#define SCHAR_MAX 127
#define UCHAR_MAX 255
#ifdef __CHAR_UNSIGNED__
#define CHAR_MIN 0
#define CHAR_MAX UCHAR_MAX
#else
#define CHAR_MIN SCHAR_MIN
#define CHAR_MAX SCHAR_MAX
#endif
#define MB_LEN_MAX 4

#define SHRT_MIN (-32767 - 1)
#define SHRT_MAX 32767
#define USHRT_MAX 65535
#define INT_MIN (-2147483647 - 1)
#define INT_MAX 2147483647
#define UINT_MAX 4294967295U
#if __SIZEOF_LONG__ == 4
#define LONG_MIN (-2147483647L - 1)
#define LONG_MAX 2147483647L
#define ULONG_MAX 4294967295UL
#else
#define LONG_MIN (-9223372036854775807L - 1)
#define LONG_MAX 9223372036854775807L
#define ULONG_MAX 18446744073709551615UL
#endif
#define LLONG_MIN (-9223372036854775807LL - 1)
#define LLONG_MAX 9223372036854775807LL
#define ULLONG_MAX 18446744073709551615ULL

/* The biggest count read or write can return. */
#define SSIZE_MAX LONG_MAX

/* The room a path needs, its zero byte included. */
#define PATH_MAX 4096

/* The longest name in a path, not counting a zero: a file's or a
   directory's own name. A longer one fails with ENAMETOOLONG. The file
   protocol's COMPONENT_MAX (J118): libc/src/descriptors.rs says it from
   there, and must say the same. */
#define NAME_MAX 255

/* Regular expressions (regex.h): the longest name of a character class
   ("alpha", "xdigit", ...) and the most a {m,n} may repeat - musl's. */
#define CHARCLASS_NAME_MAX 14
#define RE_DUP_MAX 255

/* The most symbolic links followed in one path before ELOOP: as
   sys/param.h's MAXSYMLINKS and sysconf(_SC_SYMLOOP_MAX) (qt-1: Qt's
   time zones ask it). */
#define SYMLOOP_MAX 40

/* POSIX's least for PIPE_BUF (a pipe's writes this big are whole); the
   pipe's own is pathconf(_PC_PIPE_BUF), its channel's message (qt-1:
   QProcess's pipes check it). */
#define _POSIX_PIPE_BUF 512

#ifdef __cplusplus
}
#endif

#endif
