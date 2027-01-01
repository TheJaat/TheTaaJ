/* taaj/futex.h - the kernel's private futexes, for a program's own
 * locks (webkit-1: libpas's lock, which on Linux calls
 * syscall(SYS_futex)). In libc (libc/src/futex.rs). Private: a wake
 * from another program does not meet a word in memory both map.
 *
 * A wait sleeps while the 32-bit `*word` holds `expected`; a wake wakes
 * sleepers on the same word of this program. As with every futex, a
 * wait may end for no reason: callers look at their word again. */
#ifndef _TAAJ_FUTEX_H
#define _TAAJ_FUTEX_H

#include <time.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Sleeps while *word == expected, until a taaj_futex_wake on it, the
 * relative `timeout` (NULL: none) or a signal. 0 when woken; -1 with
 * errno EAGAIN (*word was not `expected`), ETIMEDOUT, EINTR (a signal
 * came, whatever SA_RESTART says), EINVAL (a word not 4-byte aligned,
 * a timeout with a negative part or tv_nsec of a second or more) or
 * EFAULT (a null word, or one not in the program's memory). */
int taaj_futex_wait(const unsigned *word, unsigned expected, const struct timespec *timeout);

/* Wakes up to `count` threads of this program waiting on `word`; how
 * many it woke (0 for a count of 0), or -1 with errno EINVAL (a count
 * below 0, a word not 4-byte aligned) or EFAULT (a null word). */
int taaj_futex_wake(const unsigned *word, int count);

#ifdef __cplusplus
}
#endif

#endif
