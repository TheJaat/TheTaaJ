# C11 threads, nftw, syslog and ioctl

*Journal entry #NNN · J86's third part (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "The missing headers". This part is `threads.h`, `ftw.h`, `syslog.h` and `sys/ioctl.h`. J86 stays open for `complex.h` and `wordexp`.*

## What it is

- **`threads.h`: C11's threads** (`libc/c/threads.c`), each function a few lines over the pthread one, so the two can be mixed:
  - `thrd_create`, `thrd_join`, `thrd_detach`, `thrd_exit`, `thrd_sleep`, `thrd_yield`, `thrd_current` and `thrd_equal`. A thread's int result comes back through `thrd_join`; it starts at a small function that turns pthread's pointer into C11's int.
  - `mtx_*` (plain, recursive, timed), `cnd_*`, `tss_*`, `call_once`, and `thread_local` before C23.
  - **`mtx_timedlock`** has no `pthread_mutex_timedlock` to stand on yet. It tries the lock, and while another thread holds it, tries again a millisecond later (or at the deadline, if that is sooner), until it gets it or the deadline has passed. That is correct, but waits up to a millisecond longer than it must.
  - The header uses `__restrict` and the noreturn attribute, so C++ can include it too.
- **`ftw.h`: `nftw` and `ftw`,** musl's, with two changes (`libc/c/musl/UPSTREAM`):
  - **nftw** loses `pthread_setcancelstate`: TheTaaJ has no thread cancellation. It opens a directory with `O_RDONLY | O_DIRECTORY`, which `fdopendir` asks for.
  - **ftw is rewritten.** musl's called the program's three-argument function through a four-argument pointer, which C leaves undefined. Here `nftw.c`'s walk takes the program's three-argument function too (`__taaj_ftw`) and calls each function with its own type. (A first version found the function in a thread-local, through a four-argument wrapper; tcc's AArch64 linker cannot place a thread-local, so the AArch64 TCC test failed.)
- **`syslog.h`: our own** (`libc/c/syslog.c`):
  - `openlog`, `syslog`, `vsyslog`, `setlogmask` and `closelog`, with `%m` for `strerror(errno)` (its own `%` signs doubled, so they stay text).
  - Each line is one write to the kernel's debug log, which the log service (K136) keeps in `/var/log/system.log`, so two threads' lines never mix. It goes through a new `__taaj_log` in the Rust half.
  - The line is `[ident] message`, or `[ident:pid] message` with `LOG_PID`. The ident defaults to the program's name, from a new `getprogname()`, BSD's.
  - The log service reads a line's level from its words. So `LOG_ERR` and worse are written as `error: …` and `LOG_WARNING` as `warning: …`, which the service files as `error` and `warn`.
  - `LOG_PERROR` copies the line to standard error. The facility is accepted and not kept: there is one log.
- **`sys/ioctl.h`:** Linux's request numbers, which ports compile against, and `struct winsize`.
  - `ioctl` does `FIONBIO`, `FIOCLEX` and `FIONCLEX`, which are only fcntl's `F_SETFL` and `F_SETFD` by another name.
  - Every other request fails with ENOTTY, terminals' among them: no descriptor is a terminal until the desktop lane's pseudo-terminals (K44). A program asking `TIOCGWINSZ` then uses 80 columns, as it would for a pipe. A descriptor that isn't open gives EBADF.

## A bug found on the way

`fcntl(fd, F_GETFL)` on either end of a pipe failed with EINVAL. POSIX gives it for every descriptor, and the ioctl checks found it. Now a pipe's read end says `O_RDONLY` and its write end `O_WRONLY` (`descriptors.rs`). `O_NONBLOCK` is still not kept for a pipe, as `pipe2` says: its ends wait. That would be an item of its own.

## Checked

- **`with files clib`:** 21 new checks.
  - **C11 threads:** two threads adding 1000 each under one mutex, every addition there, and both results (42) through `thrd_join`; `thrd_current` and `thrd_equal`; a recursive mutex taken twice.
  - **Timeouts:** `mtx_timedlock` timing out after at least its 50 ms while another thread holds the lock, and the lock free after; `cnd_timedwait` timing out.
  - **Once and tss:** `call_once` runs once; a thread's `tss` value goes to its destructor as the thread ends; `thrd_sleep`.
  - **nftw and ftw:** `nftw` with `FTW_DEPTH` over a tree of two files and two directories, each seen once and the top directory last; `ftw` sees all four.
  - **ioctl:** `FIONBIO` on and off on a file, `F_GETFL` of a pipe's two ends, ENOTTY for `TIOCGWINSZ` on a pipe, EBADF for a descriptor not open.
  - **syslog:** errno left as it was, and `setlogmask`.
- **`boot64-test` and `aarch64-keys-test`** expect clib's line in the system log, `[clib:N] error: syslog says: no such file or directory`. The `LOG_DEBUG` line written under `setlogmask(LOG_UPTO(LOG_WARNING))` is in neither CPU's log.
- **`make conformance64-test` and `make aarch64-conformance-test`:** the table below. `api/ftw` and `api/syslog` compile now. The baselines are updated.
- **`make unsafe-check`:** `__taaj_log` and `getprogname` say why they are safe.
- The full `make test64` is for the night.

## The numbers

libc-test, before (J86's regex and iconv) and now:

| | x86_64 | AArch64 |
|---|---|---|
| Before | 290 of 419, 69.2% | 285, 68.0% |
| **Now** | **292, 69.7%** | **287, 68.5%** |

## Not done

- `complex.h` and `wordexp`: J86's last part.
- `pthread_mutex_timedlock`, which `mtx_timedlock` would then use.
- `O_NONBLOCK` for a pipe's ends.

## Testing note

| Do | You should see |
|---|---|
| `with files clib` | `library: 185 checks, all passed` |
| `log -n 50`, after `with files clib` | `[clib:N] error: syslog says: no such file or directory`, level `error` |
| A C program: `ioctl(1, TIOCGWINSZ, &ws)` | -1, errno ENOTTY |

Automated: clib, and its line in the log, in `boot64-test` and `aarch64-keys-test`; `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).
