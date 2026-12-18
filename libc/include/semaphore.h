/* semaphore.h - unnamed semaphores (J59, journal entry 253).
 * sem_open, sem_close and sem_unlink check their arguments (a name is
 * "/something" with no other '/': EINVAL; too long: ENAMETOOLONG; a
 * value past SEM_VALUE_MAX with O_CREAT: EINVAL), then fail with ENOSYS:
 * the memory a name stands for waits for /shm (semopen-1). */
#ifndef _SEMAPHORE_H
#define _SEMAPHORE_H

#include <time.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct {
    unsigned value;    /* the count */
    unsigned sleepers; /* how many wait for it to rise */
} sem_t;

#define SEM_FAILED ((sem_t *)0)
#define SEM_VALUE_MAX 2147483647

int sem_init(sem_t *sem, int shared, unsigned value);
int sem_destroy(sem_t *sem);
int sem_wait(sem_t *sem);
int sem_timedwait(sem_t *sem, const struct timespec *deadline);
int sem_trywait(sem_t *sem);
int sem_post(sem_t *sem);
int sem_getvalue(sem_t *sem, int *value);
sem_t *sem_open(const char *name, int flags, ...);
int sem_close(sem_t *sem);
int sem_unlink(const char *name);

#ifdef __cplusplus
}
#endif

#endif
