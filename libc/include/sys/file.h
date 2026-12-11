/* sys/file.h - BSD's whole-file locks, kept by the file service
 * (locks-1): held by the open file - every descriptor sharing it - until
 * LOCK_UN or its last descriptor closes. LOCK_NB: EWOULDBLOCK rather
 * than wait; EDEADLK if waiting would never end; EINTR if a signal's
 * handler runs while it waits (and the wait is dropped). Apart from fcntl's
 * record locks, as on Linux. */

#ifndef _SYS_FILE_H
#define _SYS_FILE_H

#include <fcntl.h>

#ifdef __cplusplus
extern "C" {
#endif

#define LOCK_SH 1
#define LOCK_EX 2
#define LOCK_NB 4
#define LOCK_UN 8

int flock(int fd, int operation);

#ifdef __cplusplus
}
#endif

#endif
