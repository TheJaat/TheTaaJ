# named-sem-1: named semaphores working, over `/shm`

*Journal entry #1164 · J59 and K211's last part (milestone M4). Written on MaK-WSL/sched, 2026-12-20. On mak-1223 (957efbfb4). TheTaaJ only: libc/src/semaphores.rs and named.rs (MaK-WSL's), libc/include/semaphore.h, libc/programs/clib.c's `named_semaphores`. TheJat-WSL's shm.rs and mmap.c are used as they are, unchanged.*

## Why

Named semaphores (`sem_open`, `sem_close`, `sem_unlink`) were J59's last part. semopen-1 (entry 1037) and semopen-2 (entry 1086) built everything except the memory: the name's rules, the flags, the per-process table, and the creator's ready handshake on the shared futex. The memory came from one seam, `shm_object`, with `shm_unmap` and `shm_unlink` beside it, and the seam said ENOSYS until a memory object could be kept under a name. TheJat-WSL's shm-idl-1 (entry 1043) added that: `/shm` in the file service, and libc's `shm_open`, `shm_unlink`, `ftruncate` and `mmap(MAP_SHARED)` on such an object. This branch fills in the seam and turns clib's ENOSYS checks into real ones.

## What changed

- **`libc/src/semaphores.rs`, the seam:**
  - **Where a name is kept.** `/sem` + `.` + the name: a semaphore "/x" is `/shm`'s "sem.x", as Linux keeps it in /dev/shm. So a semaphore and a shared memory object of the same name are two things. The longest semaphore name (named.rs's 251 bytes, NAME_MAX less "sem.") is still a name `/shm` takes (255).
  - **`shm_object(name, create, exclusive, mode, size)`.** With O_CREAT it first tries `shm_open(O_RDWR | O_CREAT | O_EXCL, mode)`. Success there is "made here", so exactly one program is the creator and sets the count (`named::publish`). On EEXIST without O_EXCL from the caller, it opens what is there (`O_RDWR`). If the name is unlinked between those two opens (ENOENT), it goes round again. Then it does `ftruncate(fd, 12)`, `mmap(NULL, 12, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0)` and `close(fd)` (the mapping keeps its own copy of the object: mmap.c).
  - **Both the creator and every opener size the object.** `/shm` sizes an object once, and asking for the same size again gives back that object (fileserver::shm's `size`). mmap refuses an object with no size (ENXIO). So an opener that comes between the creator's `shm_open` and its `ftruncate` sizes the object itself and maps it at once. It then sees zeros with `ready` 0, and `named::await_ready` waits on the shared futex for the creator's count. No program ever uses a count that is not yet set, and no opener sleeps or retries on ENXIO.
  - **Failures.**
    - A creator that fails after its O_EXCL open (sizing or mapping) unlinks the name again. Otherwise every later opener would wait 1 s for a count that never comes and get EAGAIN, until someone unlinked the name.
    - An opener whose object was removed before anyone sized it (ftruncate's EINVAL) goes round again with O_CREAT, or says ENOENT without it.
    - An object of the name sized to something else (a shared memory object made with `shm_open`, not a semaphore: ENOTSUP) is EINVAL.
    - After 16 rounds of a name going and coming back between the steps, it gives EAGAIN.
  - **`shm_unmap` is `munmap(address, 12)`** (mmap.c takes the whole page mapping and closes its handle). **`shm_unlink` is `shm_unlink("/sem.name")`.**
  - **`sem_open`'s `mode` goes to `shm_open`**, only with O_CREAT. `/shm` keeps it and does not check it: the program's file service channel is the permission (shm.rs).
  - **mmap and munmap are reached through `extern "C"`.** They are mmap.c's, in the same libc. shm_open, shm_unlink, ftruncate and close are called as the crate's own Rust functions.
- **`libc/src/named.rs`:** only its comments, which said ENOSYS. **`libc/include/semaphore.h`:** its note says what named semaphores do now, not ENOSYS.
- **`libc/programs/clib.c`:** `named_semaphores`.
  - semopen-1's seven refusal checks stay. Its two ENOSYS checks are gone, replaced by 17 real ones, each one `check(...)`. In `named_semaphores`, one program:
    - ENOENT without O_CREAT;
    - O_CREAT|O_EXCL makes a semaphore, and a second O_CREAT|O_EXCL gives EEXIST;
    - the semaphore's name is not a shared memory object's (`shm_open` of it gives ENOENT);
    - a second `sem_open` in one program gives the same address and the maker's count;
    - `sem_wait` takes one, and the first of two `sem_close`s leaves it working;
    - after the last close, an O_CREAT open with another value keeps the count, because the value is only the maker's;
    - `sem_trywait` gives EAGAIN at 0;
    - `sem_unlink` while open; `sem_open` of the name then gives ENOENT; the unlinked semaphore still works for the program that has it;
    - a new semaphore of the same name is another one, with its own count;
    - a second `sem_unlink` gives ENOENT; both semaphores close.
  - In the new `named_semaphores_between`, two programs, on a semaphore of their own, so the check runs whatever the first part found:
    - a child `clib sem-child NAME` (posix_spawn of /proc/self/exe) opens the name without O_CREAT and `sem_timedwait`s on it, with a 10 s deadline, so a semaphore that is not shared ends the child rather than hangs it;
    - the parent posts 100 ms later, while the child is most likely asleep on the shared futex;
    - the child must have been woken well before its deadline (under 5 s, else exit 6). sem_timedwait takes what is there when its time is up, so without this a wake lost between the programs would still pass;
    - the child posts twice, and the parent sees 2 after `waitpid`.
  - The names have the program's pid in them (`/clib-sem-PID`, `/clib-sem2-PID`) and are unlinked first, in case an earlier run ended part way.

`sem_wait`, `sem_timedwait` and `sem_post` needed no change: since K211 (sched-7) every semaphore waits and wakes with FUTEX_WAIT_SHARED / FUTEX_WAKE_SHARED, keyed by the memory object and offset where the word is mapped shared. So a named semaphore's waiter in one program is woken by a post in another. The two-program check is what proves that.

## Bugs

None found. My second reading of the diff checked:
- every `shm_open` descriptor is closed on every path, the mapping one included;
- a failed creator never leaves a name behind that is never ready;
- the creator/opener race is closed both ways: either side may size the object first, and the count is used only after `ready` (Release/Acquire, named.rs);
- the loop cannot spin forever (16 rounds);
- `shm_path` cannot overflow: check_name bounds the name at 251, and the buffer is 5 + 251 + 1 bytes;
- errno is read straight after each failing call, before anything else can change it.

## Tests

- `make libc-test`: passes. named.rs's 10 tests are unchanged and pass.
- `make cprogs64`: builds, 0 warnings.
- **`make boot64-test`** (under the test lock, KVM): passed, `library: 675 checks, all passed` (and 6 skipped, 681 in all). Run twice: before and after the two-program check was moved into its own function.
- **`make aarch64-test`**: passed. Its boots are the kernel's fault boots and run no clib, so also **`make aarch64-keys-test`**, which runs clib on AArch64: passed, `library: 681 checks, all passed`. Also run twice.
- **clippy's unsafe lints** (tools/unsafe-check.sh's `lint libc`, x86_64 and AArch64): clean. Default clippy finds nothing new in semaphores.rs or named.rs; the one error left is `pthread_spin_init`'s `not_unsafe_ptr_arg_deref`, which predates this (semopen-1 noted it).
- **Mutation:** the seam's `mmap` given MAP_PRIVATE instead of MAP_SHARED, then boot64-test: failed, `library: 2 of 668 checks failed`. The two that failed:
  - "closed and opened again ... the count kept" (the count lived only in the closed private copy);
  - the two-program check (the child mapped its own copy, never ready).

  Restored, it passes again (above). The first version of the test returned early when the reopen failed, so this mutation never reached the two-program check. That is why the check now has its own semaphore and function, and why the child must be woken well before its deadline.

## What is still missing

- Nothing of J59 or K211. A few limits remain, said here:
  - a named semaphore takes one page of `/shm` (12 bytes asked, a page mapped), under `/shm`'s 256-names limit for the whole system;
  - a program may have 32 names open at once (EMFILE past them; Linux has no such limit);
  - a creator killed between its O_EXCL open and `publish` leaves a name whose openers get EAGAIN after 1 s until someone `sem_unlink`s it. Linux has the same window: glibc builds the semaphore in a temporary file and links it under the name, which closes the window, but `/shm` has no rename.
- `/shm` objects live only as long as the file service runs, as /dev/shm's do on Linux until reboot.

## The goals

POSIX's named semaphores for the programs that use them (Python's multiprocessing, PostgreSQL-style servers, portable C), with nothing shared unless named. A name is reached only through the file service's `/shm`, on the program's own channel to it: a capability like any other, not a namespace the kernel keeps. The kernel's part stays the one it already had, the shared futex keyed by memory object and offset.

## Testing note

How a person checks it: boot TheTaaJ (`make run64`) and run `clib` in the shell. It ends with `library: N checks, all passed`, and the named semaphore checks are part of N. A failing one prints its line, e.g. "another program waits on the named semaphore, the parent's sem_post wakes it, and its two posts are seen here". By hand, in C on TheTaaJ:
- `sem_open("/x", O_CREAT, 0600, 0)` in one program and `sem_open("/x", 0)` in another give one semaphore: a `sem_wait` in either is woken by a `sem_post` in the other;
- `sem_unlink("/x")` makes a third `sem_open("/x", 0)` fail with ENOENT, while the first two keep working.

The automatic boots that run it: `boot64-test` and `aarch64-test` (both run clib).
