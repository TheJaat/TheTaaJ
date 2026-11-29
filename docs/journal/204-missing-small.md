# The small missing pieces: search.h, temporary files, strtok and the rest

*Journal entry #204 · J86's first part (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "the missing headers: `regex`, `iconv`, `wctype`, `threads.h`, `complex.h`, `search`, `ftw`/`nftw`, `wordexp`, `syslog`, `sys/ioctl.h`". After math (J34), libc-test's tests that still did not build were stopped mostly by small things - a function nobody had written, a header that did not exist. This is the part of them that is J86's and small; `regex`, `iconv` and the rest of the item are still to do.*

## The numbers

libc-test, before (J34) and now:

| | x86_64 | AArch64 |
|---|---|---|
| Before | 250 of 419, 59.7% | 245, 58.5% |
| **Now** | **266, 63.5%** | **261, 62.3%** |

Nothing that passed before fails now.

## What it is

- **`search.h`, musl's:** `hsearch` (a hash table, and its re-entrant `_r` forms), `tsearch`, `tfind`, `tdelete`, `twalk`, `tdestroy` (a balanced tree), `lsearch`, `lfind`, `insque`, `remque`.
- **Strings, musl's:**
  - `memmem` (bytes in bytes: musl's two-way search, linear time);
  - `strtok` and `strtok_r`. They were missing altogether: neither declared nor defined;
  - `strverscmp` ("file9" before "file10").
- **Random numbers, musl's:** `random`, `srandom`, `initstate` and `setstate`; the rand48 family (`drand48`, `lrand48`, `mrand48`, the `e`/`n`/`j` forms with their own state, `srand48`, `seed48`, `lcong48`). Not for secrets: `arc4random` and `getrandom` are.
- **`strptime`, musl's:** the reverse of `strftime`. It reads the names of days and months from `nl_langinfo`, which now gives them for the "C" locale (`ABDAY_1` to `MON_12`, `AM_STR`, `PM_STR`, `T_FMT_AMPM`), in musl's order: each set of short names followed by the full ones, read as one run.
- **Temporary files, TheTaaJ's own** (`libc/c/temp.c`):
  - `mkstemp`, `mkostemp`, `mkdtemp`. The six `X` become letters and digits from the kernel's generator, and the file is made with `O_EXCL`, so only if new; a name taken is tried again, a hundred times. Their parameter is `pattern` in `stdlib.h`, not POSIX's `template`: C++ includes the header too, and there `template` is a keyword (the night test: libc++ did not build).
  - `tmpfile`: one of those in `/tmp`, removed at once. It lives on while open, as the file service keeps a removed file for whoever holds it.
- **The environment and the clock:** `clearenv`; `tzset`, with `tzname` ("UTC"), `timezone` and `daylight`. TheTaaJ keeps UTC, and J103 is the time zones.
- **`O_ACCMODE`** in `fcntl.h`, which POSIX asks for there.
- **`libc/c/musl/`:** the copied files with an `UPSTREAM`, as `libm/` has. A `musl.h` gives them what musl's internal headers did: `hidden`, `weak_alias` and `random`'s lock. musl's code warns about sign comparisons under TheTaaJ's `-Wextra -Werror`, so that one warning is off for this directory alone.

## Left out on purpose: semaphores and barriers are J59's

I wrote `semaphore.h` (unnamed semaphores on a futex; `sem_open` ENOSYS) and `pthread_barrier_*`. They made libc-test pass three more tests. Then I read J86's row again: "`semaphore.h` is J59's". J59, "the missing POSIX thread calls (semaphores, barriers, ...)", is in the `sched` lane, MaK-WSL's, which is working. Taking another active lane's item needs the user's say, so they are not in this branch. The patch is kept, for the user to give to J59 or to say take it.

## Found on the way

- **`strtok` didn't exist.** It is one of the oldest functions in C, and nobody had asked for it until libc-test did.
- **The tests that now build and fail say honest things:**
  - `functional/stat` wants `/dev` entries to be character devices;
  - `functional/utime` wants to set a file's times with `futimens`;
  - `regression/fflush-exit` forks;
  - `functional/sem_open` stays unbuilt, with `semaphore.h` (above).

## In other lanes' files

`Makefile`: `temp` and `LIBC_MUSL` in the C half, and `-Wno-sign-compare` for `musl/`.

## Checked

- `make libc-test`.
- `make conformance64-test` and `make aarch64-conformance-test`: the table above, nothing worse. The baselines are updated.
- `unsafe-check`.
- `boot64-test` and `aarch64-keys-test`: run with the semaphores in; taking them out removed only what no program uses.
- The full `make test64` is for the night.

## Testing note

| Do | You should see |
|---|---|
| `make conformance64-test` | 266 of 419, 63.5% |
| A C program: `char t[] = "/tmp/xXXXXXX"; int fd = mkstemp(t);` | A new file, its name in `t` |
| `strtok` over "a,b,,c" with "," | "a", "b", "c" |

Automated: `make conformance64-test` and `make aarch64-conformance-test` (both part of `make test64`).
