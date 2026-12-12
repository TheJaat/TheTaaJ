# Futexes in shared memory (sched-7, K211)

*Journal entry #371 · MaK-WSL/desktop, 2026-12-08, the user's overnight order ("complete all the smaller gaps"): K211's first part, a futex word several programs map. Written on `origin/main`, its own branch. K100's rest (groups of processes), also in the order for this branch, is not done: written down under What is left.*

## What was missing

A futex's waiters met by process and address (`futex.rs`, entry 253). Two programs that map the same memory object see one word at two addresses, in two processes, so a thread of one could never wake a thread of the other. Neither could one program that maps an object twice, through its second mapping. libc's `PTHREAD_PROCESS_SHARED` was defined in `pthread.h` and did nothing: there was no `pthread_mutexattr_setpshared`, and `sem_init`'s `pshared` was ignored.

## What was done

### The kernel: two calls

- **`FUTEX_WAIT_SHARED` (70)** - `(address, expected, deadline)`, the deadline in nanoseconds as `FUTEX_WAIT_NS`'s.
- **`FUTEX_WAKE_SHARED` (71)** - `(address, count)`.

Where the word is in a memory object mapped shared (not copy-on-write, K201), the waiter's key is the object and the offset in it (`process::shared_word`: an object is always mapped whole, so the offset is the address less the mapping's start). Anywhere else - reserved memory, a private mapping - the key is the process's own address, as Linux's shared futexes fall back. So the shared calls are always safe to use.

- **The buckets are the same 64:** a key's "space" is the process's number, or the object's address in the kernel's half, which no process number reaches.
- **Each shared waiter holds a reference to its object:** the object and its frames cannot go while it waits, and no other object can be given its key meanwhile.
- **Private and shared waiters never meet:** a private wake through a shared word wakes no shared waiter. `FUTEX_REQUEUE` stays private.
- **The calls are new numbers, not changed ones:** `SYSCALLS_VERSION` stays 1. A program that does not use them is unchanged.

### `taaj`

`futex_wait_shared`, `futex_wait_shared_once` (not waited through a signal, for cancellation points) and `futex_wake_shared`.

### libc

- **Semaphores always wait and wake by the shared calls.** One in a memory object two programs map works between them, as `sem_init(sem, 1, n)` asks. One in a program's own memory is its own, as before.
- **Mutexes:**
  - `pthread_mutexattr_setpshared` and `getpshared` are new; `SHARED` is a bit of the mutex's kind, kept by `settype`;
  - a process-shared mutex sleeps and wakes by the shared calls;
  - owners are thread numbers, which are a program's own, so between programs a mutex is only held or not held. A recursive, error-checking or robust one is still for one program (written in `pthread.h`).
- **Conditions:**
  - `pthread_condattr_setpshared` and `getpshared` are new, a bit beside the clock, kept in the condition with it;
  - a process-shared condition waits and wakes by the shared calls;
  - its broadcast wakes every waiter instead of moving them to the mutex (K70's requeue): the mutex's address is only the last waiter's program's, and the requeue is private.

## Bugs

1. **A K98 bound missed hid K211's check** (not K211's own bug).
   - **Evidence:** the first `thread64-test`: "threadcheck did not exit with code 0". `threadcheck` panicked in `client_pays`: "a client on 5 ms in 50 made three calls of 10 ms in 250 ms" (the bound is 270). The new check, placed after it, never ran.
   - **Cause:** `client_pays` is a timing check, and it has missed under load before (who-does-what, MaK-WSL's item 4 from `test-lessons-2`). The host was busy with another session's boots.
   - **Fix:** `shared_futexes` runs before the timing checks, so a bound missed there cannot hide it. `client_pays` is unchanged: it is K98's, and alone it passes.
   - **Proof:** the second run passed whole: `a futex word met through two mappings of one object, all passed (K211)`, and the same calls took 300 ms.

K211 itself: the kernel built with no warning, and `threads`' 64 checks passed the first time.

## What is left (K211's rest)

- **Named semaphores** (`sem_open`): they need names every program finds, and a memory object behind each - libc has no `shm_open` yet.
- **Robust mutexes between programs:** the kernel would have to be told who holds one, so that an owner's death is seen by the other program.
- **A waited-on page under K88's pager:** a shared waiter holds its object. A paged object's page can still be written out while a thread waits on it; the wake still finds the waiter, by object and offset, not by frame.
- **K100's rest, groups of processes** (a user's or a job's processes sharing one share): not started this night. The bookkeeping is `policy::Groups` (tested, entry 254). The design: a process's `sched::Group` gets a parent, whose count is its runnable processes, and `account` scales virtual time by the count at each level. A process would start in a group its starter names.
- **Barriers and spin locks:** `pthread_barrierattr_setpshared` and `pthread_spin_init`'s `pshared` are not looked at. Spin locks need nothing; barriers wait privately.

## Testing note

- `make thread64-test` (and `aarch64-thread-test`):
  - `threadcheck` maps one memory object twice. A thread sleeps on the first word through one mapping and is woken through the other by `futex_wake_shared`, while a private wake there finds nobody; then a shared wait's deadline. It prints `threadcheck: a futex word met through two mappings of one object, all passed (K211)`.
  - `threads` checks the new attributes, and 4 threads on a process-shared mutex, condition and semaphore (8000 additions exact, a broadcast, a semaphore posted 4 times) in `threads: N checks, all passed`.
