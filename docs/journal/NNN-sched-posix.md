# Futexes by bucket, a broadcast that moves waiters, semaphores and barriers, and timed waits to the nanosecond

*Journal entry #NNN · a step, MaK-WSL/sched's K70 (futexes without one shared list), J59 (the POSIX thread calls still missing; most of it) and K191's fine timeouts. Written on MaK-WSL/sched, overnight (the user's order of 2026-11-30: build the lanes, nothing merged).*

## Why

K70: every futex call of every process took one lock, the list of all waiters. A wake woke a whole shared queue, and everyone in it who was not chosen went back to sleep. A condition variable's broadcast woke every waiter at once, so all of them could fight for the mutex, and all but one went to sleep again on it.

J59: ports ask for semaphores, barriers and spin locks, `pthread_cancel` and `pthread_kill`.

K191: `pthread_cond_timedwait` and `sem_timedwait` waited to the tick, 10 ms, although the kernel has had a one-shot timer since K24.

## What changed

**1. Futexes by bucket** (K70; `kernel/kernel64/src/futex.rs`).
- 64 buckets, chosen by process and address, each with its own lock. A waiter has its own wait queue (empty and allocation-free until it sleeps): a wake takes only its bucket's lock, and wakes the waiters it chose, each through its own queue. No one else wakes.
- A waiter's address is atomic. A timed-out or killed waiter finds its bucket again if a requeue moved it meanwhile.

**2. FUTEX_REQUEUE** (K70; call 50). If the word still holds the value expected, it wakes up to `wake` waiters and moves up to `more` of the rest to another address, without waking them. Both buckets' locks are taken in number order, so two requeues going opposite ways cannot deadlock.
- libc's `pthread_cond_broadcast` wakes one waiter and moves the others to the mutex, where each unlock wakes the next. `pthread_cond_t` records the mutex its waiters gave back (8 more bytes: 16 in all). When no one has waited yet, or the sequence moved on, the broadcast wakes everyone, as before.
- **Bug found while designing it, fixed before it ran:** after a requeue the moved waiters sleep on the mutex's word, but nothing had set the mutex's "someone waits" bit. A thread woken from the condition, taking the free mutex by the fast path, would have released it without waking anyone, and the moved waiters would sleep for ever. A condition wait now always takes the mutex back "as waited for" (`acquire_waited`), so its unlock wakes the next, down the chain.
- `threads.c` has a new check: 8 waiters, 500 rounds of one broadcast each. One lost link in the chain and it hangs.

**3. J59** (libc's new `semaphores.rs`; `semaphore.h`, `pthread.h`).
- Unnamed semaphores: `sem_init`, `sem_destroy`, `sem_wait`, `sem_timedwait`, `sem_trywait`, `sem_post` (EOVERFLOW at SEM_VALUE_MAX), `sem_getvalue`. Named ones (`sem_open`, `sem_close`, `sem_unlink`) are ENOSYS: nothing keeps names every process can find.
- Barriers: `pthread_barrier_*`, one serial thread a round.
- Spin locks: `pthread_spin_*`.
- `pthread_cancel`, deferred only. A thread ends with PTHREAD_CANCELED at its next cancellation point: `pthread_testcancel`, and the start of `pthread_cond_wait`, `pthread_join` and `sem_wait`. Also `pthread_setcancelstate`. `pthread_setcanceltype` refuses asynchronous (EINVAL) rather than say yes and not do it.
- `pthread_kill`: signal 0 says whether the thread runs (ESRCH if not). Any other signal goes to the process: TheTaaJ's signals are a process's, so a handler may run on another thread than the one named.
- `threads.c` checks all of these: 3,000 posts taken by 3 threads under a spin lock, `sem_trywait` and `sem_timedwait` on 0, a barrier of 4 threads for 200 phases with none ahead and one serial thread a phase, a spin lock held and free, a thread cancelled while it spins.
- `sched_setaffinity` was already there (K20).

**4. Timed waits to the nanosecond** (K191's fine timeouts; call 51, FUTEX_WAIT_NS). It is FUTEX_WAIT with the deadline in the monotonic clock's nanoseconds. `pthread_cond_timedwait` and `sem_timedwait` use it: a deadline is no longer rounded up to the next tick. The host tests say so (`deadlines_are_kept_to_the_nanosecond`).

## Bugs

**1. A broadcast's moved waiters would have slept for ever** - above, 2: found while designing the requeue, fixed before it ran. The proof is `threads.c`'s 500 broadcasts.

## How I checked it

On MaK-WSL, under the test lock, on 2026-11-30 (20:41-20:50, KVM for the PC boots):

| Test | Result |
|---|---|
| `thread64-test` | passed |
| `aarch64-thread-test` | passed |
| `boot64-test` (with `smp64-test`) | passed |
| `aarch64-test` | all passed |

The host tests (`kernel64-test`'s, the C library's) passed before the commit. A full `make test64` has not been run on this branch.

## What is still missing

- **K191's timers:** still one per process (`timer_create`'s second is EAGAIN), signalling SIGALRM; no SIGEV_THREAD or SIGEV_NONE, no overrun count. Several need a timer thread in libc, or timers in the kernel. `poll` and OBJECT_WAIT_UNTIL still wait to the tick.
- **J59's rest:** robust mutexes (a mutex whose owner died: EOWNERDEAD); cancelling a thread inside a wait already begun, which needs a wake-up for one thread, not a signal to the process; `pthread_kill` to one thread; named semaphores.

## Testing note

```
make thread64-test
```

| Look for | You should see |
|---|---|
| `build/thread64.log` | `threads: N checks, all passed`, among them "500 broadcasts to 8 waiters" and the J59 checks |

Automated: `make thread64-test` (x86 and AArch64 `threads.c`), `make test64`.
