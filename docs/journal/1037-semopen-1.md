# Named semaphores, the half before `/shm` (semopen-1)

*Journal entry #1037 · MaK-WSL/sched, 2026-12-18 (J59, the user's "go ahead with the agreed items both MaK-WSL and TheJat-WSL"). On main 63ee58680.*

## Why

J59's last part is named semaphores: `sem_open`, `sem_close` and `sem_unlink` have failed with ENOSYS since sched-posix (entry 253), because nothing in TheTaaJ keeps a memory object under a name. The plan agreed with TheJat-WSL (MaK-WSL's mail 388, item 6; their mail 292: "yes, idl first, with a limit") splits it three ways:
1. fs (TheJat-WSL's): SHM_OPEN(name, create, exclusive, size) and SHM_UNLINK in `idl/files.idl`, a `/shm` namespace held in memory, charged to fs under a limit;
2. libc's descriptors (TheJat-WSL's): `shm_open`, `shm_unlink`, a memory descriptor kind, `ftruncate` on it, `mmap(MAP_SHARED)` of it;
3. `sem_open` and its two partners over them (MaK-WSL's: `libc/src/semaphores.rs`, sched-posix's and sched-7's file).

Everything in part 3 that does not need the memory itself can be built and tested now, so that when `/shm` lands only one function's body changes. That is this branch.

## What changed

- **`libc/src/named.rs` (new), the deciding, with no system calls** - compiled alone by `make libc-test`, as imaged.rs is:
  - `check_name`: POSIX's "/somename" as Linux reads it: one leading '/', at least one byte after it, no other '/', at most 251 bytes after it (NAME_MAX less Linux's "sem." prefix, so a name that works here works there). EINVAL, or ENAMETOOLONG for the length.
  - `asked`: the flags. O_CREAT; O_EXCL only with O_CREAT (alone it is undefined in POSIX, ignored as Linux does); the value read only when creating, EINVAL past SEM_VALUE_MAX.
  - `Table<N>`: this process's open names. A second `sem_open` of a name returns the same address, as POSIX requires ("the same semaphore address"); opens are counted and never wrap; `sem_close` unmaps only at the last close; a close of an address `sem_open` never gave (or closed already) is EINVAL. A fixed table, no heap - 32 names, EMFILE past them.
  - `Object`: a named semaphore's memory is a `sem_t` (its two words, so `sem_wait` and the rest work on it unchanged) followed by `ready`.
  - `publish` and `await_ready`: the creator sets the count, then `ready` (Release), then wakes every waiter; an opener that maps the object a moment after it was made waits on `ready` (Acquire) before using the count, at most 1 s - a creator stopped between its two steps - then EAGAIN. The futex calls and the clock are behind a trait (`Waits`), so the tests drive the handshake with a fake clock.
- **`libc/src/semaphores.rs`:** `sem_open`, `sem_close`, `sem_unlink` do all of the above, under a mutex (two threads opening one name at once map it once). The memory comes from one seam, `shm_object(name, create, exclusive, size)`, which says ENOSYS; its comment names the calls that replace its body once `/shm` exists:
  - `shm_open("/name", O_RDWR | (create ? O_CREAT : 0) | (exclusive ? O_EXCL : 0), 0600)`;
  - `ftruncate(fd, size)` when it made it;
  - `mmap(0, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0)`;
  - `close(fd)`.

  "Made here" is the O_EXCL open's success: a creator that raced another sees EEXIST and opens again without O_CREAT. `shm_unmap` and `shm_unlink` are the other two seams.
- **`sem_open` is declared with four fixed arguments** (`name, flags, mode, value`). C's is variadic, and libc's variadic entry points are otherwise C wrappers (fcntl.c's `open`). But on every ABI TheTaaJ builds for (System V x86-64, AAPCS64, RISC-V and LoongArch LP64), an integer passed through `...` lands in the same register a named one would. `mode` and `value` are read only with O_CREAT, when the caller passed them. A new C file would have meant three shared build lists (Makefile, libc/build.taaj, libc/c/Makefile.taaj) for one call.
- **`libc/include/semaphore.h`:** its note says what is checked and what waits for `/shm`.
- **`libc/programs/clib.c`:** `named_semaphores`, 9 checks (additions only):
  - a name without '/', with a second '/', or '/' alone is EINVAL; a long one is ENAMETOOLONG;
  - a value past SEM_VALUE_MAX is EINVAL;
  - a good name is ENOSYS;
  - `sem_close` of a `sem_t` of its own is EINVAL;
  - `sem_unlink` of a good name is ENOSYS, and of a bad one EINVAL.

  When `/shm` is there, the ENOSYS lines become the real checks.
- **`Makefile`:** `libc-test` compiles and runs named.rs's tests, after imaged.rs's.

Nothing a program sees changes, except that a bad name or value is now refused as POSIX says rather than with ENOSYS.

## Bugs

None found in the code changed. My second reading checked:
- the lock is held from the table look-up to the insert, so a name is mapped at most once per process;
- a full table is found before mapping (`has_room`), so nothing is mapped that could not be kept;
- an opener that gives up unmaps what it mapped, and so does an insert that fails;
- `name_bytes` reads no further than a name may be plus one byte, never past the caller's NUL;
- O_CREAT|O_EXCL of a name already open in this process is EEXIST without asking `/shm`.

One clippy error shows in semaphores.rs, at `pthread_spin_init`'s `lock.write` (not_unsafe_ptr_arg_deref). It predates this branch (origin/main has the same line) and is left for its own change.

## Tests

- `named.rs` alone, as `make libc-test` runs it (`rustc --edition 2021 --test`): 8 tests pass:
  - the name's rules;
  - the flags;
  - a second open returns the same address, and closes count down;
  - a full table refuses, and a closed slot is used again;
  - opens never wrap;
  - the creator's handshake;
  - an opener waiting for a creator, and giving up after 1 s;
  - the object starting as a `sem_t`.
- A mutation - the "no other '/'" rule taken out - fails `names_follow_posix_and_linux`.
- libc builds for x86_64 (clippy) and AArch64 (`cargo build --release --target aarch64-unknown-none`). Nothing new from clippy in the changed files: two `Result<_, ()>` warnings were fixed with named error types.
- clib.c passes `clang -fsyntax-only -Wall -Wextra` against TheTaaJ's own headers.
- `tools/journal-check.py` and `tools/lanes-check.py` pass.

## What is still missing

- **The seam's body**, after TheJat-WSL's `/shm`: their idl entry, then `shm_open`, `ftruncate` and `mmap(MAP_SHARED)` in libc. Then `shm_object` becomes the four calls in its comment, `shm_unmap` becomes `munmap`, and `shm_unlink` becomes `shm_unlink`. `sem_open`'s `mode` then goes to `shm_open`.
- **Then the real checks:** clib's ENOSYS lines become a semaphore made, opened twice to the same address, posted by one program and waited for by another (a pshared check across `posix_spawn`, as sched-7's), unlinked while open.
- **A semaphore opened in a parent stays in its table after a spawn's exec**: correct, since exec starts a new process with a new table, but worth a check then.

## The goals

POSIX's named semaphores for programs that use them (Python's multiprocessing, PostgreSQL-style servers, portable C code), with nothing shared unless named. A name is reachable only through the file service's `/shm`, under its limit and the caller's view of it - a capability like any other, not a global namespace the kernel keeps. Two programs meet at a name only if both may.

## Testing note

No boot was run: the branch was built and host-tested only. Tonight's boots for it: clib64-test and aarch64-clib-test (clib's 9 new checks, through boot64-test and aarch64-test, which run clib) and kernel64-test (whose `libc-test` part compiles and runs named.rs's 8 tests).
