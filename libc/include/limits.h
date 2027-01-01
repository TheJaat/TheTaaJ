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

/* The bits in a long and in an int (XSI). */
#if __SIZEOF_LONG__ == 4
#define LONG_BIT 32
#else
#define LONG_BIT 64
#endif
#define WORD_BIT 32

/* nice's middle (sys/resource.h: priorities -20 to 19). */
#define NZERO 20

/* The most supplementary groups a process has: TheTaaJ has no groups
   (grp.h), so a process has none, and any number is true; musl's. */
#define NGROUPS_MAX 32

/* The utilities' limits (POSIX's bc, expr, sort and line-reading
   tools): the least POSIX allows, which no tool here falls short of. */
#define BC_BASE_MAX 99
#define BC_DIM_MAX 2048
#define BC_SCALE_MAX 99
#define BC_STRING_MAX 1000
#define COLL_WEIGHTS_MAX 2
#define EXPR_NEST_MAX 32
#define LINE_MAX 2048

/* Message catalogs (nl_types.h, libc/c/catalog.c): the most sets, the
   most messages in one, the longest message, the longest LANG name -
   POSIX's least, and the catalogs read here take more. */
#define NL_SETMAX 255
#define NL_MSGMAX 32767
#define NL_TEXTMAX 2048
#define NL_LANGMAX 14

/* POSIX's least values for the limits above and the system's other
   limits (what a portable program may count on everywhere): fixed
   numbers, the same on every system. */
#define _POSIX_AIO_LISTIO_MAX 2
#define _POSIX_AIO_MAX 1
#define _POSIX_ARG_MAX 4096
#define _POSIX_CHILD_MAX 25
#define _POSIX_CLOCKRES_MIN 20000000
#define _POSIX_DELAYTIMER_MAX 32
#define _POSIX_HOST_NAME_MAX 255
#define _POSIX_LINK_MAX 8
#define _POSIX_LOGIN_NAME_MAX 9
#define _POSIX_MAX_CANON 255
#define _POSIX_MAX_INPUT 255
#define _POSIX_MQ_OPEN_MAX 8
#define _POSIX_MQ_PRIO_MAX 32
#define _POSIX_NAME_MAX 14
#define _POSIX_NGROUPS_MAX 8
#define _POSIX_OPEN_MAX 20
#define _POSIX_PATH_MAX 256
#define _POSIX_RE_DUP_MAX 255
#define _POSIX_RTSIG_MAX 8
#define _POSIX_SEM_NSEMS_MAX 256
#define _POSIX_SEM_VALUE_MAX 32767
#define _POSIX_SIGQUEUE_MAX 32
#define _POSIX_SSIZE_MAX 32767
#define _POSIX_SS_REPL_MAX 4
#define _POSIX_STREAM_MAX 8
#define _POSIX_SYMLINK_MAX 255
#define _POSIX_SYMLOOP_MAX 8
#define _POSIX_THREAD_DESTRUCTOR_ITERATIONS 4
#define _POSIX_THREAD_KEYS_MAX 128
#define _POSIX_THREAD_THREADS_MAX 64
#define _POSIX_TIMER_MAX 32
#define _POSIX_TTY_NAME_MAX 9
#define _POSIX_TZNAME_MAX 6
#define _POSIX2_BC_BASE_MAX 99
#define _POSIX2_BC_DIM_MAX 2048
#define _POSIX2_BC_SCALE_MAX 99
#define _POSIX2_BC_STRING_MAX 1000
#define _POSIX2_CHARCLASS_NAME_MAX 14
#define _POSIX2_COLL_WEIGHTS_MAX 2
#define _POSIX2_EXPR_NEST_MAX 32
#define _POSIX2_LINE_MAX 2048
#define _POSIX2_RE_DUP_MAX 255
#define _XOPEN_IOV_MAX 16
#define _XOPEN_NAME_MAX 255
#define _XOPEN_PATH_MAX 1024

#ifdef __cplusplus
}
#endif

#endif
