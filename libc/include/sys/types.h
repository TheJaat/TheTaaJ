/* sys/types.h - the types the system's functions use. */
#ifndef _SYS_TYPES_H
#define _SYS_TYPES_H

#ifdef __cplusplus
extern "C" {
#endif

#include <stddef.h>

/* A size that can also say "it failed": -1. size_t's signed twin: on
 * i686 (K175) int, as the compilers' size_t is unsigned int there. */
#ifndef __TAAJ_SSIZE_T /* stdio.h has it too (getline) */
#define __TAAJ_SSIZE_T
#if __SIZEOF_LONG__ == 4
typedef int ssize_t;
#else
typedef long ssize_t;
#endif
#endif

/* A place in a file, or a distance between two: bytes, with a sign.
 * 64 bits on every machine (long long on i686), as the file protocol's
 * sizes are. (stdio.h has it too.) */
#ifndef __TAAJ_OFF_T
#define __TAAJ_OFF_T
#if __SIZEOF_LONG__ == 4
typedef long long off_t;
#else
typedef long off_t;
#endif
#endif

/* A process's number (getpid; time.h has it too). */
#ifndef __TAAJ_PID_T
#define __TAAJ_PID_T
typedef int pid_t;
#endif

/* Any of a process's, a user's or a group's number: waitid's (POSIX
 * puts it here, where programs look for it; sys/wait.h had it before
 * cmake-2, and libarchive, not finding it, made one of its own). */
typedef unsigned int id_t;

/* What stat (sys/stat.h) says about a file. TheTaaJ's files have no
 * owners, permissions or links yet; the types are here for the fields
 * that will say so, and are 0 or made up (sys/stat.h says which). */
typedef unsigned int uid_t;
typedef unsigned int gid_t;
typedef unsigned int mode_t;
/* 64 bits on every machine: the Rust half fills struct stat with u64s
 * and i64s (libc/src/status.rs). */
#if __SIZEOF_LONG__ == 4
typedef unsigned long long dev_t;
typedef unsigned long long ino_t;
typedef unsigned long long nlink_t;
typedef long long blksize_t;
typedef long long blkcnt_t;
#else
typedef unsigned long dev_t;
typedef unsigned long ino_t;
typedef unsigned long nlink_t;
typedef long blksize_t;
typedef long blkcnt_t;
#endif

/* Seconds since 1970, and processor time (time.h has them too, as C
 * says; POSIX says here as well). */
#ifndef _TIME_T_DEFINED
#define _TIME_T_DEFINED
/* 64 bits everywhere, as time.h says. */
#if __SIZEOF_LONG__ == 4
typedef long long time_t;
#else
typedef long time_t;
#endif
#endif
#ifndef _CLOCK_T_DEFINED
#define _CLOCK_T_DEFINED
typedef long clock_t;
#endif

/* A clock's and a timer's name (time.h's clock_gettime and
 * timer_create; time.h has them too). */
#ifndef __TAAJ_CLOCKID_T
#define __TAAJ_CLOCKID_T
typedef int clockid_t;
typedef void *timer_t;
#endif

/* Microseconds, with a sign: struct timeval's tv_usec (sys/time.h). */
typedef long suseconds_t;

/* A file system's block and file counts (sys/statvfs.h has them too). */
#ifndef __TAAJ_FSBLKCNT_T
#define __TAAJ_FSBLKCNT_T
#if __SIZEOF_LONG__ == 4
typedef unsigned long long fsblkcnt_t;
typedef unsigned long long fsfilcnt_t;
#else
typedef unsigned long fsblkcnt_t;
typedef unsigned long fsfilcnt_t;
#endif
#endif

/* The key of XSI's interprocess objects (sys/ipc.h's ftok). */
typedef int key_t;

/* The threads' types, as POSIX has sys/types.h give them. */
#include <bits/pthread_types.h>

#ifdef __cplusplus
}
#endif

#endif
